//! `start_method`: a Bake-off or Hill climb run on a ticket, with its council, a rubric frozen
//! for the run, a round cap and the best commit so far. While a run is going, every council on
//! its ticket is the run's; a run ends at its round cap, when its ticket keeps an attempt,
//! when review starts, when a new run starts, or when the ticket is accepted or closed.
use crate::*;
use workspace_core::council;
use workspace_core::method::{MAX_ROUNDS, Method, MethodRun, RunState};

impl Host {
    pub(crate) fn start_method(&mut self, caller: &Session, args: &Value) -> Result<Value> {
        service::only_arguments(
            "start_method",
            args,
            &["ticket_id", "method", "council", "rounds", "rubric"],
        )?;
        let string = |key: &str| args[key].as_str().with_context(|| format!("Missing {key}"));
        let mut ticket = self.owned_ticket(&caller.id, string("ticket_id")?)?;
        ensure!(
            ticket.is_open(),
            "Ticket \"{}\" is {}; a method runs only on an open ticket",
            ticket.title,
            ticket.state
        );
        let named = string("method")?;
        let method = Method::named(named).with_context(|| {
            format!("There is no method named {named}. Methods: Standard, Bake-off, Hill climb.")
        })?;
        ensure!(
            method != Method::Standard,
            "Standard needs no method run: assign an implementer, then verify_ticket"
        );
        let council = self.council_to_convene(string("council")?)?.name();
        let rounds = args["rounds"]
            .as_u64()
            .filter(|n| (1..=u64::from(MAX_ROUNDS)).contains(n))
            .with_context(|| format!("rounds is a whole number from 1 to {MAX_ROUNDS}"))?;
        let criteria: Vec<String> = serde_json::from_value(args["rubric"].clone())
            .context("rubric is a list of criteria")?;
        let rubric = council::rubric(&criteria)?;
        let head = worktrees::head(Path::new(&ticket.worktree))?;
        if let Some(previous) = ticket.method_runs.iter_mut().find(|r| r.is_running()) {
            previous.end("a new run started");
        }
        let run = MethodRun {
            number: ticket.method_runs.len() as u32 + 1,
            method,
            council,
            round_cap: rounds as u32,
            rubric,
            start_commit: head.clone(),
            best_commit: head,
            councils: vec![],
            state: RunState::Running,
            ended: None,
            started_at: now(),
        };
        ticket.method_runs.push(run.clone());
        self.atomically(|host| {
            host.save_ticket(&ticket)?;
            Self::event(
                &host.db,
                &caller.project_id,
                Some(&caller.id),
                "method_started",
                &format!("{}; {} {}", ticket.id, run.method.name(), run.number),
            )
        })?;
        Ok(json!({
            "run": run.number,
            "method": run.method.name(),
            "council": run.council,
            "rounds": run.round_cap,
            "rubric": run.rubric,
            "best_commit": run.best_commit,
            "note": "The rubric is frozen for this run: convene_council on this ticket uses the run's council and rubric, and a different one starts a new run with start_method.",
        }))
    }
}
