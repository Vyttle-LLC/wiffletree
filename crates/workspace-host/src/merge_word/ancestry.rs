//! Whether a reviewed head contains a commit, as Git answers it, always off the host thread.
use super::*;

/// One question: whether `head` contains `commit`, or without a head, whether the repository has
/// the commit at all.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Question {
    pub repository: PathBuf,
    pub head: Option<String>,
    pub commit: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Contains,
    /// Both are known, so this never changes.
    Without,
    /// A commit is not in the repository, until its objects change.
    Unknown(Objects),
    /// Git gave no answer, such as at its time limit; asked again after the next pass.
    Failed,
}
/// A repository's object folder and when a file was last added to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Objects {
    folder: PathBuf,
    changed: Option<SystemTime>,
}
impl Objects {
    fn of(folder: PathBuf) -> Self {
        // A loose object changes its own folder only, of which there are at most 256.
        let modified = |path: PathBuf| fs::metadata(path).and_then(|m| m.modified()).ok();
        let inner = fs::read_dir(&folder).into_iter().flatten().flatten();
        let changed = (inner.map(|entry| entry.path()))
            .chain([folder.clone()])
            .filter_map(modified)
            .max();
        Self { folder, changed }
    }
    pub(crate) fn may_have_changed(&self) -> bool {
        Self::of(self.folder.clone()) != *self
    }
}
pub(crate) type Answers = HashMap<Question, Answer>;

/// Asks Git each question.
pub(crate) fn ask(questions: &[Question], git: &publish::GitTool) -> Answers {
    (questions.iter())
        .map(|question| (question.clone(), answer(question, git)))
        .collect()
}

/// The answers of a job that stopped before it gave any.
pub(crate) fn unanswered(questions: &[Question]) -> Answers {
    (questions.iter())
        .map(|question| (question.clone(), Answer::Failed))
        .collect()
}

fn answer(question: &Question, git: &publish::GitTool) -> Answer {
    let path = question.repository.as_path();
    let code = |args: &[&str]| Some(git(path, args).ok()?.status.code());
    let Some(folder) = git(path, &["rev-parse", "--git-common-dir"])
        .ok()
        .filter(|answer| answer.status.success())
        .map(|answer| path.join(answer.output.trim()).join("objects"))
    else {
        return Answer::Failed;
    };
    // Before Git is asked, so a file added meanwhile asks again.
    let objects = Objects::of(folder);
    let commit = format!("{}^{{commit}}", question.commit);
    match code(&["cat-file", "-e", &commit]) {
        Some(Some(0)) => {}
        Some(Some(_)) => return Answer::Unknown(objects),
        Some(None) | None => return Answer::Failed,
    }
    let Some(head) = &question.head else {
        return Answer::Without;
    };
    match code(&["merge-base", "--is-ancestor", &question.commit, head]) {
        Some(Some(0)) => Answer::Contains,
        Some(Some(1)) => Answer::Without,
        Some(Some(_)) => Answer::Unknown(objects),
        Some(None) | None => Answer::Failed,
    }
}
