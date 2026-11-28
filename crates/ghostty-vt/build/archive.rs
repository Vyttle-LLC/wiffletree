//! The pinned libghostty-vt release: one URL, one SHA-256. Nothing else is ever linked. Shared by
//! build.rs, the bindings generator and the tests.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const URL: &str =
    "https://release.files.ghostty.org/libghostty-vt/1.0.2/ghostty-vt-1.0.2.xcframework.zip";
pub const FILE_NAME: &str = "ghostty-vt-1.0.2.xcframework.zip";
pub const SHA256: &str = "15477209ce86ad1c944f217e925c84acf796ecc51aba7a935aaa1a7769890bd6";
/// Ghostty's release key. A new SHA-256 is pinned only for an archive whose `.minisig` it signed.
pub const SIGNING_KEY: &str = "RWQlAjJC23149WL2sEpT/l0QKy7hMIFhYdQOFy0Z7z7PbneUgvlsnYcV";
/// Names a folder that holds the archive, for a build without the network.
pub const DIRECTORY_VARIABLE: &str = "GHOSTTY_VT_DIR";

const LARGEST_DOWNLOAD: &str = "67108864";
const MEMBER_FOLDER: &str = "ghostty-vt.xcframework/macos-arm64_x86_64";

/// The verified archive, in `out`. It comes from `directory` when one is given, and then never
/// from the network.
pub fn obtain(
    directory: Option<&Path>,
    out: &Path,
    download: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let archive = out.join(FILE_NAME);
    let unverified = out.join(format!("{FILE_NAME}.unverified"));
    if let Some(directory) = directory {
        let source = directory.join(FILE_NAME);
        std::fs::copy(&source, &unverified).map_err(|error| {
            format!(
                "{DIRECTORY_VARIABLE} is set, but {} cannot be read: {error}.\n\
                 Download {URL} into that folder, or unset {DIRECTORY_VARIABLE} to let the build \
                 download it.",
                source.display()
            )
        })?;
        keep_if_verified(&unverified, &archive).map_err(|error| {
            format!(
                "{} {error}\nReplace it with the file from {URL}, or unset {DIRECTORY_VARIABLE}.",
                source.display()
            )
        })?;
        return Ok(archive);
    }
    if sha256(&archive).is_ok_and(|found| found == SHA256) {
        return Ok(archive);
    }
    download(&unverified).map_err(|error| {
        format!(
            "{URL} could not be downloaded: {error}.\n\
             Check the network and build again, or put the file in a folder and set \
             {DIRECTORY_VARIABLE} to that folder."
        )
    })?;
    keep_if_verified(&unverified, &archive).map_err(|error| {
        format!(
            "The file downloaded from {URL} {error}\n\
             It was deleted. If the network is not altering downloads, the release changed: do not \
             update the pin unless its .minisig verifies with Ghostty's key {SIGNING_KEY}."
        )
    })?;
    Ok(archive)
}

fn keep_if_verified(unverified: &Path, archive: &Path) -> Result<(), String> {
    let found = sha256(unverified)?;
    if found != SHA256 {
        let _ = std::fs::remove_file(unverified);
        return Err(format!(
            "does not have the pinned SHA-256.\nexpected {SHA256}\nfound    {found}"
        ));
    }
    std::fs::rename(unverified, archive).map_err(|error| format!("could not be kept: {error}."))
}

fn sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("could not be read: {error}."))?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Downloads the archive. It ignores the user's curl configuration and follows no redirect.
pub fn download(to: &Path) -> Result<(), String> {
    run(Command::new("/usr/bin/curl")
        .args(["--disable", "--silent", "--show-error", "--fail"])
        .args(["--proto", "=https", "--retry", "3"])
        .args(["--connect-timeout", "30", "--max-time", "600"])
        .args(["--max-filesize", LARGEST_DOWNLOAD, "--output"])
        .arg(to)
        .arg(URL))
}

/// Unpacks the macOS library for one architecture, returning the folder to link from.
pub fn unpack_library(archive: &Path, out: &Path, architecture: &str) -> Result<PathBuf, String> {
    unzip(archive, out, &format!("{MEMBER_FOLDER}/libghostty-vt.a"))?;
    let folder = out.join("lib");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    run(Command::new("/usr/bin/lipo")
        .arg(out.join(MEMBER_FOLDER).join("libghostty-vt.a"))
        .args(["-thin", architecture, "-output"])
        .arg(folder.join("libghostty-vt.a")))?;
    Ok(folder)
}

/// Unpacks the C headers, returning the folder to include from.
pub fn unpack_headers(archive: &Path, out: &Path) -> Result<PathBuf, String> {
    unzip(archive, out, &format!("{MEMBER_FOLDER}/Headers/*"))?;
    Ok(out.join(MEMBER_FOLDER).join("Headers"))
}

fn unzip(archive: &Path, out: &Path, member: &str) -> Result<(), String> {
    run(Command::new("/usr/bin/unzip")
        .args(["-q", "-o"])
        .arg(archive)
        .arg(member)
        .arg("-d")
        .arg(out))
}

fn run(command: &mut Command) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("{} did not start: {error}", command.get_program().display()))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{} failed ({}): {}",
        command.get_program().display(),
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}
