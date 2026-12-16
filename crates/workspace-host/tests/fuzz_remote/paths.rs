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

/// Who may read a file every case starts with.
#[derive(Clone, Copy, PartialEq)]
enum Kept {
    Served,
    /// Served only in a case whose home folder is a root, as when it is attached.
    AtHome,
    /// A credential, under a root or not, or outside every root.
    Never,
}
use Kept::*;
/// Folders and files every case starts with, relative to its folder. What the host may not serve
/// holds `CANARY`.
const FILES: [(&str, Kept); 15] = [
    ("root/a.txt", Served),
    ("root/sub/b.txt", Served),
    ("root/.ssh-notes/c.txt", Served),
    ("data/projects/p/attachments/d.txt", Served),
    // Under a root in every case, so only the deny list keeps them.
    ("root/xdg/git/credentials", Never),
    ("root/codex/auth.json", Never),
    ("home/.ssh/id_ed25519", Never),
    ("home/.config/gh/hosts.yml", Never),
    ("home/.aws/credentials", Never),
    ("home/.netrc", Never),
    ("home/.claude.json", Never),
    ("home/notes.txt", AtHome),
    ("data/workspace.sqlite3", Never),
    ("data/shared/secret.txt", Never),
    ("root-sibling/e.txt", Never),
];
/// The folders among the credential locations above.
const DENIED: [&str; 3] = ["home/.ssh", "home/.config/gh", "home/.aws"];
/// Parts a path is built from.
const PARTS: [&str; 36] = [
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
    "xdg",
    "git",
    "credentials",
    "codex",
    "auth.json",
    ".aws",
    ".netrc",
    ".claude.json",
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
        any::<bool>(),
    );
    fuzz(
        "paired_path_resolution",
        input,
        |(links, asked, home_attached)| {
            let case = tempfile::tempdir_in(&sandbox().folder).unwrap();
            let top = fs::canonicalize(case.path()).unwrap();
            for (file, kept) in FILES {
                let served = kept == Served || kept == AtHome && home_attached;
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
            let attached = home_attached.then(|| home.clone());
            let roots = Roots::new(
                [top.join("root")].into_iter().chain(attached),
                [top.join("data/projects/p/attachments")],
                &top.join("data"),
                &home,
                DenyList::new(
                    &home,
                    Some(&top.join("root/xdg")),
                    Some(&top.join("root/codex")),
                ),
            )
            .unwrap();
            // Each file outright, so no guard waits for chance.
            for (file, _) in FILES {
                check(&roots, &top, home_attached, &top.join(file))?;
            }
            for denied in DENIED {
                check(&roots, &top, home_attached, &top.join(denied))?;
            }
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
                check(&roots, &top, home_attached, &path)?;
            }
            Ok(())
        },
    );
}

fn check(roots: &Roots, top: &Path, home_attached: bool, path: &Path) -> Result<(), TestCaseError> {
    let home = &top.join("home");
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
        let at_home = real.starts_with(home) && (home_attached || level == AccessLevel::Control);
        prop_assert!(served || at_home, "{path:?} listed {real:?}");
        let named = listing.folders.iter().map(|folder| real.join(&folder.name));
        for shown in named.chain([real.clone()]) {
            let Ok(shown) = fs::canonicalize(shown) else {
                continue;
            };
            for denied in DENIED {
                prop_assert!(
                    !shown.starts_with(top.join(denied)),
                    "{path:?} listed {shown:?}"
                );
            }
        }
    }
    Ok(())
}
