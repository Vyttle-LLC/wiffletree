//! Quiet projects for the desktop load scenario (`docs/performance/desktop-under-load.md`): a
//! workspace the size of a person's, beside the many-agents fixture's busy ones. Opens the store
//! directly, so run it while its host is stopped.
//!
//! `quiet_projects add <dir> <open> <archived>` adds that many open and archived projects to the
//! store `many_agents seed <dir>` built, each with a coordinator and three tickets with an
//! idle implementer on the fixture's first repository.
use anyhow::{Context, Result};
use std::path::Path;
use workspace_core::{Provider, Role};
use workspace_host::Host;

const TICKETS: usize = 3;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["add", dir, open, archived] => add(dir, open.parse()?, archived.parse()?),
        _ => anyhow::bail!(
            "Usage: quiet_projects add <fixture folder> <open projects> <archived projects>"
        ),
    }
}

fn add(dir: &str, open: usize, archived: usize) -> Result<()> {
    let mut host =
        Host::open_set_up(Path::new(dir).join("home")).context("open the fixture's store")?;
    let repository =
        (host.repositories()?.into_iter().next()).context("the fixture's repository")?;
    for p in 0..open + archived {
        let project = host.create_project(&format!("Quiet project {p}"))?;
        let root = (host.sessions()?.into_iter())
            .find(|s| s.project_id == project.id && s.parent_id.is_none())
            .context("coordinator")?;
        host.attach_repository(&project.id, &repository.path, "HEAD")?;
        for t in 0..TICKETS {
            let title = format!("Quiet ticket {p}.{t}: a title as long as a real one");
            let ticket = host.create_ticket(&root.id, &repository.id, &title, "A brief.")?;
            host.assign_ticket(
                &ticket.id,
                Role::Implementer,
                Provider::Claude,
                "Work through the ticket",
                None,
            )?;
        }
        if p >= open {
            host.set_archived(&root.id, true)?;
        }
    }
    println!("Added {open} open and {archived} archived projects");
    Ok(())
}
