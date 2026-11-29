//! Where a new terminal can open: the project's folder, its open tickets' worktrees, its
//! repositories and the home folder.
use std::path::{Path, PathBuf};
use workspace_core::{Snapshot, Ticket, TicketState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    Worktree,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) kind: Kind,
    /// Its line in the menu.
    pub(crate) label: String,
    /// What the line says at its end.
    pub(crate) detail: String,
    /// The tab's name.
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Group {
    pub(crate) title: Option<&'static str>,
    pub(crate) places: Vec<Place>,
}

/// The menu for a project, without its empty groups.
pub(crate) fn menu(snapshot: &Snapshot, project: &str, home: &Path) -> Vec<Group> {
    let groups = [
        Group {
            title: Some("New terminal in"),
            places: project_folder(snapshot, project).into_iter().collect(),
        },
        Group {
            title: Some("Ticket worktrees"),
            places: worktrees(snapshot, project),
        },
        Group {
            title: Some("Repositories"),
            places: repositories(snapshot, project, home),
        },
        Group {
            title: None,
            places: vec![home_folder(home)],
        },
    ];
    groups
        .into_iter()
        .filter(|group| !group.places.is_empty())
        .collect()
}

/// The folder of a conversation: its ticket's worktree, or the project's.
pub(crate) fn of_session(snapshot: &Snapshot, session: &str, home: &Path) -> Place {
    let runtime = snapshot.runtimes.iter().find(|r| r.session_id == session);
    let ticket = runtime
        .and_then(|runtime| runtime.ticket_id.as_ref())
        .and_then(|id| snapshot.tickets.iter().find(|ticket| ticket.id == *id))
        .filter(|ticket| !ticket.worktree.is_empty());
    if let Some(ticket) = ticket {
        return worktree(snapshot, ticket);
    }
    let session = snapshot.sessions.iter().find(|s| s.id == session);
    session
        .and_then(|session| project_folder(snapshot, &session.project_id))
        .unwrap_or_else(|| home_folder(home))
}

fn project_folder(snapshot: &Snapshot, project: &str) -> Option<Place> {
    let project = snapshot.projects.iter().find(|p| p.id == project)?;
    let path = PathBuf::from(project.home.as_ref()?);
    let mut ends = path.components().rev().take(2).collect::<Vec<_>>();
    ends.reverse();
    Some(Place {
        kind: Kind::Folder,
        label: "Project folder".into(),
        detail: ends.iter().collect::<PathBuf>().display().to_string(),
        name: "Project folder".into(),
        path,
    })
}

fn worktrees(snapshot: &Snapshot, project: &str) -> Vec<Place> {
    let coordinates = |ticket: &&Ticket| {
        (snapshot.sessions.iter()).any(|s| s.id == ticket.coordinator_id && s.project_id == project)
    };
    (snapshot.tickets.iter())
        .filter(|ticket| !matches!(ticket.state, TicketState::Accepted | TicketState::Closed))
        .filter(|ticket| !ticket.worktree.is_empty())
        .filter(coordinates)
        .map(|ticket| worktree(snapshot, ticket))
        .collect()
}

fn worktree(snapshot: &Snapshot, ticket: &Ticket) -> Place {
    let repository = (snapshot.repositories.iter())
        .find(|r| r.id == ticket.repository_id)
        .map_or(String::new(), |r| r.name.clone());
    let name = if repository.is_empty() {
        ticket.title.clone()
    } else {
        format!("{} · {repository}", ticket.title)
    };
    Place {
        kind: Kind::Worktree,
        label: ticket.title.clone(),
        detail: repository,
        name,
        path: PathBuf::from(&ticket.worktree),
    }
}

fn repositories(snapshot: &Snapshot, project: &str, home: &Path) -> Vec<Place> {
    (snapshot.project_repositories(project).into_iter())
        .map(|repository| {
            let path = PathBuf::from(&repository.path);
            Place {
                kind: Kind::Folder,
                label: repository.name.clone(),
                detail: path
                    .parent()
                    .map_or(String::new(), |p| abbreviated(p, home)),
                name: repository.name.clone(),
                path,
            }
        })
        .collect()
}

fn home_folder(home: &Path) -> Place {
    Place {
        kind: Kind::Folder,
        label: "Home folder".into(),
        detail: "~".into(),
        name: "Home folder".into(),
        path: home.into(),
    }
}

fn abbreviated(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ticket_store;

    type Lines<'a> = Vec<(&'a str, &'a str)>;

    fn lines(groups: &[Group]) -> Vec<(Option<&str>, Lines<'_>)> {
        (groups.iter())
            .map(|group| {
                let places = group.places.iter();
                let lines = places.map(|p| (p.label.as_str(), p.detail.as_str()));
                (group.title, lines.collect())
            })
            .collect()
    }

    #[test]
    fn the_menu_lists_the_projects_folder_worktrees_and_repositories_and_home() {
        let (directory, host, root, ticket) = ticket_store();
        let snapshot = host.snapshot().unwrap();
        // The host gives paths with symbolic links resolved.
        let home = std::fs::canonicalize(directory.path()).unwrap();
        let groups = menu(&snapshot, &root.project_id, &home);
        assert_eq!(
            lines(&groups),
            [
                (
                    Some("New terminal in"),
                    vec![("Project folder", "projects/calls")]
                ),
                (
                    Some("Ticket worktrees"),
                    vec![("Fix inbound calls", "sagechat-sms")]
                ),
                (Some("Repositories"), vec![("sagechat-sms", "~")]),
                (None, vec![("Home folder", "~")]),
            ]
        );
        let worktree = &groups[1].places[0];
        assert_eq!(worktree.path, Path::new(&ticket.worktree));
        assert_eq!(worktree.name, "Fix inbound calls · sagechat-sms");
        assert_eq!(groups[2].places[0].path, home.join("sagechat-sms"));
    }

    #[test]
    fn closed_tickets_and_other_projects_are_not_listed() {
        let (directory, mut host, root, _) = ticket_store();
        let other = host.create_project("Other").unwrap();
        let mut snapshot = host.snapshot().unwrap();
        let titles = |snapshot: &Snapshot, project: &str| -> Vec<_> {
            let groups = menu(snapshot, project, directory.path());
            groups.into_iter().map(|group| group.title).collect()
        };
        let worktrees = Some("Ticket worktrees");
        assert!(titles(&snapshot, &root.project_id).contains(&worktrees));
        assert!(!titles(&snapshot, &other.id).contains(&worktrees));
        let path = std::mem::take(&mut snapshot.tickets[0].worktree);
        assert!(!titles(&snapshot, &root.project_id).contains(&worktrees));
        snapshot.tickets[0].worktree = path;
        for state in [TicketState::Accepted, TicketState::Closed] {
            snapshot.tickets[0].state = state;
            assert!(!titles(&snapshot, &root.project_id).contains(&worktrees));
        }
    }

    #[test]
    fn a_conversation_opens_in_its_own_folder() {
        let (directory, host, root, ticket) = ticket_store();
        let mut snapshot = host.snapshot().unwrap();
        let home = directory.path();
        let project = of_session(&snapshot, &root.id, home);
        assert_eq!(project.name, "Project folder");
        let runtime = workspace_core::SessionRuntime {
            session_id: "worker".into(),
            ticket_id: Some(ticket.id.clone()),
            ..snapshot.runtimes[0].clone()
        };
        snapshot.runtimes.push(runtime);
        let worker = of_session(&snapshot, "worker", home);
        assert_eq!(worker.path, Path::new(&ticket.worktree));
        assert_eq!(of_session(&snapshot, "nobody", home).path, home);
    }
}
