//! The build's fetch refuses anything but the pinned archive. A good archive is not tested here:
//! this test binary only exists because the build verified and linked one.

#[allow(dead_code)]
#[path = "../build/archive.rs"]
mod archive;

use archive::{DIRECTORY_VARIABLE, FILE_NAME, SHA256, URL, obtain};
use std::path::Path;

fn never(_: &Path) -> Result<(), String> {
    panic!("a build with a local folder must not use the network")
}

fn write(bytes: &'static [u8]) -> impl FnOnce(&Path) -> Result<(), String> {
    move |to| std::fs::write(to, bytes).map_err(|error| error.to_string())
}

fn files(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).expect("the folder exists");
    entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_download_with_another_hash_is_refused_and_deleted() {
    let out = tempfile::tempdir().unwrap();
    let error = obtain(None, out.path(), write(b"tampered")).unwrap_err();
    assert!(error.contains(SHA256) && error.contains(URL), "{error}");
    assert!(error.contains(archive::SIGNING_KEY), "{error}");
    assert!(files(out.path()).is_empty());
}

#[test]
fn a_failed_download_says_what_to_do() {
    let out = tempfile::tempdir().unwrap();
    let error = obtain(None, out.path(), |_| Err("no route to host".into())).unwrap_err();
    assert!(error.contains("no route to host"), "{error}");
    assert!(
        error.contains(URL) && error.contains(DIRECTORY_VARIABLE),
        "{error}"
    );
}

#[test]
fn an_archive_altered_after_it_was_kept_is_downloaded_again() {
    let out = tempfile::tempdir().unwrap();
    std::fs::write(out.path().join(FILE_NAME), b"altered").unwrap();
    let mut asked = false;
    let error = obtain(None, out.path(), |_| {
        asked = true;
        Err("offline".into())
    });
    assert!(asked && error.is_err());
}

#[test]
fn a_local_folder_without_the_archive_is_refused_without_the_network() {
    let (folder, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let error = obtain(Some(folder.path()), out.path(), never).unwrap_err();
    assert!(
        error.contains(FILE_NAME) && error.contains(DIRECTORY_VARIABLE),
        "{error}"
    );
    assert!(files(out.path()).is_empty());
}

#[test]
fn a_local_archive_with_another_hash_is_refused_and_left_alone() {
    let (folder, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(folder.path().join(FILE_NAME), b"another version").unwrap();
    let error = obtain(Some(folder.path()), out.path(), never).unwrap_err();
    assert!(error.contains(SHA256), "{error}");
    assert!(files(out.path()).is_empty());
    assert_eq!(files(folder.path()), [FILE_NAME]);
}

#[cfg(target_os = "macos")] // Only there does the build keep an archive.
#[test]
fn a_local_folder_is_not_bypassed_by_an_archive_kept_earlier() {
    let (folder, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let kept = Path::new(env!("OUT_DIR")).join(FILE_NAME);
    std::fs::copy(kept, out.path().join(FILE_NAME)).unwrap();
    assert!(obtain(Some(folder.path()), out.path(), never).is_err());
}
