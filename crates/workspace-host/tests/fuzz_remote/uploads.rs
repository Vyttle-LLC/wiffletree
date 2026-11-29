//! Sequences of upload pieces, checked against a model of what is stored: each upload holds the
//! pieces it was given, in order, and nothing is written or deleted outside its own folder.
use crate::fuzz_support::*;
use crate::remote_support::base64;
use proptest::{prelude::*, sample::Index};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};
use workspace_core::{UPLOAD_KEPT_MS, UPLOAD_PIECE_BYTES};
use workspace_host::Host;

#[derive(Clone, Debug)]
enum Offset {
    End,
    Zero,
    Any(u64),
}
#[derive(Clone, Debug)]
enum Step {
    Piece(Index, Index, Offset, Vec<u8>),
    /// A piece that is not base64, or one over the limit.
    Text(Index, Index, String),
    Long(Index, Index, usize),
    Named(String, String),
    Wait(i64),
}
const IDS: [&str; 14] = [
    "a", "A", "b", "B", "\u{e9}", "e\u{301}", "c-1", "..", ".", "", "a/b", "../x", "a\0b",
    "long-id",
];
const NAMES: [&str; 8] = [
    "a.txt", "b.txt", "..", "../a.txt", "", "é.png", ".hidden", "a/b",
];

fn step() -> impl Strategy<Value = Step> {
    let offset = prop_oneof![
        5 => Just(Offset::End),
        2 => Just(Offset::Zero),
        1 => any::<u64>().prop_map(Offset::Any),
    ];
    let bytes = prop::collection::vec(any::<u8>(), 0..64);
    prop_oneof![
        8 => (any::<Index>(), any::<Index>(), offset, bytes).prop_map(|(i, n, o, b)| Step::Piece(i, n, o, b)),
        1 => (any::<Index>(), any::<Index>(), any::<String>()).prop_map(|(i, n, t)| Step::Text(i, n, t)),
        1 => (any::<Index>(), any::<Index>(), 0usize..64).prop_map(|(i, n, over)| Step::Long(i, n, over)),
        1 => (any::<String>(), any::<String>()).prop_map(|(i, n)| Step::Named(i, n)),
        1 => prop::sample::select(vec![1, UPLOAD_KEPT_MS - 1, UPLOAD_KEPT_MS]).prop_map(Step::Wait),
    ]
}

/// Which ids are one folder on this file system, as those that differ only in case are on macOS.
struct Folding(PathBuf);
impl Folding {
    fn new(scratch: PathBuf) -> Self {
        fs::create_dir(&scratch).unwrap();
        Self(scratch)
    }
    fn same(&self, one: &str, other: &str) -> bool {
        let folder = self.0.join(one);
        if fs::create_dir(&folder).is_err() {
            return false;
        }
        let same = self.0.join(other).exists();
        fs::remove_dir(folder).unwrap();
        same
    }
}

/// By id: the name, the bytes, and when it was last touched.
type Held = HashMap<String, (String, Vec<u8>, i64)>;

/// Takes in a piece past the end of any upload: it stores nothing and starts none, and one the
/// host takes, such as an empty one, keeps its upload for another hour.
fn touched(held: &mut Held, id: &str, taken: bool, now: i64) -> Result<(), TestCaseError> {
    held.retain(|_, (_, _, at)| now - *at < UPLOAD_KEPT_MS);
    if taken {
        let upload = held.get_mut(id);
        let (_, _, at) = upload.ok_or_else(|| TestCaseError::fail("it started an upload"))?;
        *at = now;
    }
    Ok(())
}

#[test]
fn paired_upload_sequences() {
    let steps = prop::collection::vec(step(), 1..40);
    let data = tempfile::tempdir_in(&sandbox().folder).unwrap();
    let folding = Folding::new(sandbox().folder.join("folding"));
    let host = RefCell::new((Host::open(data.path()).unwrap(), 0));
    fuzz("paired_upload_sequences", steps, |steps| {
        let (host, now) = &mut *host.borrow_mut();
        // Every upload of the case before has expired.
        let mut now = {
            *now += 1000 * UPLOAD_KEPT_MS;
            *now
        };
        let before = entries(data.path());
        let mut held = Held::new();
        for step in steps {
            match step {
                Step::Wait(ms) => now += ms,
                Step::Piece(id, name, offset, bytes) => {
                    let (id, name) = (*id.get(&IDS), *name.get(&NAMES));
                    held.retain(|_, (_, _, at)| now - *at < UPLOAD_KEPT_MS);
                    let end = held.get(id).map_or(0, |(_, bytes, _)| bytes.len() as u64);
                    let offset = match offset {
                        Offset::End => end,
                        Offset::Zero => 0,
                        Offset::Any(at) => at,
                    };
                    let stored = host.upload_piece(id, name, offset, &base64(&bytes), now);
                    let plain = |s: &str| !["", ".", ".."].contains(&s) && !s.contains(['/', '\0']);
                    let begins =
                        |id: &str| offset == 0 && !held.keys().any(|other| folding.same(other, id));
                    let allowed = plain(id)
                        && plain(name)
                        && (held.get(id)).map_or_else(|| begins(id), |(held, ..)| held == name);
                    prop_assert_eq!(stored.is_ok(), allowed, "{:?} {:?}: {:?}", id, name, stored);
                    if let Ok(stored) = stored {
                        let upload = held.entry(id.into()).or_insert((name.into(), vec![], now));
                        if offset == end {
                            upload.1.extend(&bytes);
                        }
                        upload.2 = now;
                        prop_assert_eq!(stored.stored, upload.1.len() as u64);
                    }
                }
                Step::Text(id, name, text) => {
                    let (id, name) = (*id.get(&IDS), *name.get(&NAMES));
                    let stored = host.upload_piece(id, name, u64::MAX, &text, now);
                    touched(&mut held, id, stored.is_ok(), now)?;
                }
                Step::Long(id, name, over) => {
                    let long = base64(&vec![7; UPLOAD_PIECE_BYTES + 1 + over]);
                    let stored = host.upload_piece(id.get(&IDS), name.get(&NAMES), 0, &long, now);
                    prop_assert!(stored.is_err());
                }
                Step::Named(id, name) => {
                    let stored = host.upload_piece(&id, &name, u64::MAX, "YQ==", now);
                    touched(&mut held, &id, stored.is_ok(), now)?;
                }
            }
            let outside: Vec<String> = entries(data.path())
                .into_iter()
                .filter(|name| name != "uploads" && !before.contains(name))
                .collect();
            prop_assert!(outside.is_empty(), "wrote {:?}", outside);
        }
        for (id, (name, bytes, at)) in held {
            if now - at < UPLOAD_KEPT_MS {
                let file = data.path().join("uploads").join(id).join(name);
                prop_assert_eq!(fs::read(file).unwrap(), bytes);
            }
        }
        Ok(())
    });
}

/// The data folder's entries, but for the store's own side files.
fn entries(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.contains("sqlite"))
        .collect()
}
