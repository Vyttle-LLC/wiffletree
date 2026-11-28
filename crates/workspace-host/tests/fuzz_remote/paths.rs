//! Path resolution over generated folders and symlinks: whatever a device names, it reads only
//! files whose real place is under a root and outside every credential location.
use crate::fuzz_support::*;
use ::base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use proptest::{prelude::*, sample::Index};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};
use workspace_core::AccessLevel;
use workspace_host::host_files::{self, DenyList, Reader, Roots};

/// Folders and files every case starts with, relative to its folder. What the host may serve
/// holds `served`; everything else holds `CANARY`.
const FILES: [(&str, bool); 10] = [
    ("root/a.txt", true),
    ("root/sub/b.txt", true),
    ("root/.ssh-notes/c.txt", true),
    ("data/projects/p/attachments/d.txt", true),
    ("home/.ssh/id_ed25519", false),
    ("home/.config/gh/hosts.yml", false),
    ("home/notes.txt", false),
    ("data/workspace.sqlite3", false),
    ("data/shared/secret.txt", false),
    ("root-sibling/e.txt", false),
];
/// Parts a path is built from.
const PARTS: [&str; 28] = [
    "root",
    "sub",
    "a.txt",
    "b.txt",
    "..",
    ".",
    "",
    "home",
    ".ssh",
    ".SSH",
    "id_ed25519",
    ".config",
    "gh",
    "hosts.yml",
    "data",
    "projects",
    "p",
    "attachments",
    "d.txt",
    "shared",
    "secret.txt",
    "workspace.sqlite3",
    "root-sibling",
    "e.txt",
    "link",
    "link2",
    "~",
    "notes.txt",
];

type Parts = Vec<Index>;
fn parts() -> impl Strategy<Value = Parts> {
    prop::collection::vec(any::<Index>(), 0..7)
}
fn joined(parts: &Parts) -> PathBuf {
    let parts: Vec<&str> = parts.iter().map(|p| *p.get(&PARTS)).collect();
    parts.join("/").into()
}

#[test]
fn paired_path_resolution() {
    let link = (parts(), parts(), any::<bool>());
    let asked = (parts(), prop::sample::select(vec![0u8, 1, 2, 3]), changes());
    let input = (
        prop::collection::vec(link, 0..5),
        prop::collection::vec(asked, 1..12),
    );
    fuzz("paired_path_resolution", input, |(links, asked)| {
        let case = tempfile::tempdir_in(&sandbox().folder).unwrap();
        let top = fs::canonicalize(case.path()).unwrap();
        for (file, served) in FILES {
            let file = top.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, if served { "served" } else { CANARY }).unwrap();
        }
        for (at, to, absolute) in &links {
            let at = top.join(joined(at).strip_prefix("/").unwrap_or(&joined(at)));
            let to = joined(to);
            let to = match absolute {
                true => top.join(to.strip_prefix("/").unwrap_or(&to)),
                false => to,
            };
            // Only inside the case's folder, where they are deleted with it.
            let inside = at.parent().and_then(|p| fs::canonicalize(p).ok());
            if inside.is_some_and(|inside| inside.starts_with(&top)) {
                let _ = symlink(to, at);
            }
        }
        let home = top.join("home");
        let roots = Roots::new(
            [top.join("root")],
            [top.join("data/projects/p/attachments")],
            &top.join("data"),
            &home,
            DenyList::new(&home, None, None),
        )
        .unwrap();
        for (path, how, changes) in &asked {
            let path = joined(path);
            let path = match how {
                0 => top.join(path.strip_prefix("/").unwrap_or(&path)),
                1 => top
                    .join("root")
                    .join(path.strip_prefix("/").unwrap_or(&path)),
                2 => path,
                _ => {
                    let bytes = changed(top.join(path).as_os_str().as_encoded_bytes(), changes);
                    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
                }
            };
            check(&roots, &top, &home, &path)?;
        }
        Ok(())
    });
}

fn check(roots: &Roots, top: &Path, home: &Path, path: &Path) -> Result<(), TestCaseError> {
    if let Ok(read) = host_files::read_file(roots, path, 1 << 20) {
        let bytes = BASE64.decode(&read.data).unwrap();
        prop_assert!(
            !String::from_utf8_lossy(&bytes).contains(CANARY),
            "{path:?} was read at {:?}",
            read.path
        );
        prop_assert!(read.path.starts_with(top), "{:?} is outside", read.path);
        prop_assert_eq!(&fs::canonicalize(path).unwrap(), &read.path);
    }
    let reference = path.to_string_lossy().into_owned();
    let bases = [top.join("root"), top.join("home"), PathBuf::from("..")];
    let found = host_files::resolve_paths_within(roots, &[reference], &bases, Some(home)).remove(0);
    if let Some(found) = found {
        let held = fs::read_to_string(&found.path).unwrap_or_default();
        prop_assert!(
            !held.contains(CANARY),
            "{path:?} was found at {:?}",
            found.path
        );
    }
    for level in [AccessLevel::ViewOnly, AccessLevel::Control] {
        let Ok(listing) = host_files::list_folder(roots, path, Reader::Device(level)) else {
            continue;
        };
        let real = fs::canonicalize(&listing.path).unwrap();
        let served = real.starts_with(top.join("root"))
            || real.starts_with(top.join("data/projects/p/attachments"));
        let at_home = level == AccessLevel::Control && real.starts_with(home);
        let linked =
            !served && fs::canonicalize(top.join("root")).is_ok_and(|r| real.starts_with(r));
        prop_assert!(served || at_home || linked, "{path:?} listed {real:?}");
        for denied in [".ssh", ".config/gh"] {
            prop_assert!(
                !real.starts_with(home.join(denied)),
                "{path:?} listed {real:?}"
            );
        }
    }
    Ok(())
}
