//! `publish_branch`: the host opens a pull request from a branch on origin into another for the
//! project coordinator, such as a plan's feature branch into the default branch, or changes the
//! open one's title and description. Both branches are already on origin, so nothing is pushed,
//! and nothing is merged. The checks that read the store run on the host thread; `gh` runs off
//! it, and GitHub's own refusals, such as a branch not on origin, are passed on as they are.
use crate::*;

/// A pull request to open or update, checked against the store.
pub(crate) struct BranchPublish {
    checkout: PathBuf,
    /// `github.com/owner/name`, so `GH_HOST` cannot point `gh` at another GitHub.
    repository: String,
    branch: String,
    base: String,
    title: Option<String>,
    body: Option<String>,
}

impl Host {
    pub(crate) fn prepare_branch_publish(
        &self,
        caller: &str,
        args: &Value,
    ) -> Result<BranchPublish> {
        let string = |key: &str| args[key].as_str().with_context(|| format!("Missing {key}"));
        let coordinator = self.session(caller)?;
        ensure!(
            coordinator.role == Role::ProjectOrchestrator,
            "Only the project coordinator opens a pull request between branches; a ticket's pull request opens with publish_ticket"
        );
        let repository = self.repository(string("repository_id")?)?;
        self.ensure_uses(&self.project(&coordinator.project_id)?, &repository)?;
        let branch = string("branch")?;
        text(branch, 255)?;
        let base = match args["base"].as_str() {
            Some(base) => base,
            None => origin_branch(&repository.base).with_context(|| {
                format!(
                    "{}'s base does not track origin; give base",
                    repository.name
                )
            })?,
        };
        text(base, 255)?;
        ensure!(
            branch != base,
            "branch and base are both {branch}; a pull request needs two branches. Nothing was sent."
        );
        // Before the protected check, which knows branches by their bare names.
        ensure!(
            branches::is_branch_name(Path::new(&repository.path), branch)?,
            "\"{branch}\" is not a valid branch name. Nothing was sent."
        );
        if let Some(why) = ProtectedBranches::of(&repository).why(branch) {
            bail!("{branch} is protected: {why}. Nothing was sent.");
        }
        let (title, body) = (args["title"].as_str(), args["body"].as_str());
        ensure!(
            title.is_some() || body.is_some(),
            "Give title, body or both. Nothing was sent."
        );
        publish::pull_request_words(title, body)?;
        let name = repository
            .github_identity()
            .with_context(|| format!("{} has no GitHub origin", repository.name))?;
        Ok(BranchPublish {
            checkout: repository.path.into(),
            repository: format!("{}/{name}", repositories::GITHUB_HOST),
            branch: branch.into(),
            base: base.into(),
            title: title.map(Into::into),
            body: body.map(Into::into),
        })
    }
}

impl BranchPublish {
    /// Opens the pull request, or edits the open one from the branch into the base, and replies
    /// with its number and URL.
    pub(crate) fn run(&self, gh: &publish::Tool<runtime::GhAnswer>) -> Result<Value> {
        let (branch, base) = (self.branch.as_str(), self.base.as_str());
        let reply = |status: &str, number: u64, url: &str| {
            json!({"status": status, "number": number, "url": url, "branch": branch,
                "base": base, "next": "Only the human merges it."})
        };
        let Some((number, url)) = self.open_pull_request(gh)? else {
            let title = self.title.as_deref().with_context(|| {
                format!("No pull request from {branch} into {base} is open, so publish_branch opens one: give its title. Nothing was sent.")
            })?;
            let args = [
                "pr",
                "create",
                "--repo",
                &self.repository,
                "--head",
                branch,
                "--base",
                base,
                "--title",
                title,
                "--body",
                self.body.as_deref().unwrap_or_default(),
            ];
            let answer = self.gh(gh, &args)?;
            let url = (answer.lines().map(str::trim))
                .rfind(|line| line.starts_with("https://"))
                .context("gh pr create printed no pull request URL")?;
            let number = (url.rsplit('/').next())
                .and_then(|n| n.parse().ok())
                .context("gh pr create printed no pull request number")?;
            return Ok(reply("opened", number, url));
        };
        let number_text = number.to_string();
        let mut args = vec!["pr", "edit", &number_text, "--repo", &self.repository];
        if let Some(title) = &self.title {
            args.extend(["--title", title]);
        }
        if let Some(body) = &self.body {
            args.extend(["--body", body]);
        }
        self.gh(gh, &args)?;
        Ok(reply("updated", number, &url))
    }

    /// The open pull request from the branch into the base, if there is one. `--head` matches
    /// the branch name only, so a fork's pull request from a branch of the same name is skipped.
    fn open_pull_request(
        &self,
        gh: &publish::Tool<runtime::GhAnswer>,
    ) -> Result<Option<(u64, String)>> {
        let args = [
            "pr",
            "list",
            "--repo",
            &self.repository,
            "--head",
            &self.branch,
            "--base",
            &self.base,
            "--state",
            "open",
            "--json",
            "number,url,isCrossRepository",
        ];
        let listed: Vec<Value> = serde_json::from_str(&self.gh(gh, &args)?)?;
        let own = listed
            .iter()
            .find(|pr| pr["isCrossRepository"].as_bool() == Some(false));
        let Some(pr) = own else {
            return Ok(None);
        };
        let number = pr["number"].as_u64().context("gh pr list gave no number")?;
        let url = pr["url"].as_str().context("gh pr list gave no URL")?;
        Ok(Some((number, url.to_owned())))
    }

    /// `gh`'s output, or GitHub's refusal as `gh` reports it.
    fn gh(&self, gh: &publish::Tool<runtime::GhAnswer>, args: &[&str]) -> Result<String> {
        let answer = gh(&self.checkout, args)?;
        ensure!(
            answer.status.success(),
            "gh {} {} failed: {}. Nothing was sent.",
            args[0],
            args[1],
            answer.error.trim()
        );
        Ok(answer.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::publish::tests::{Fixture, Remote, fixture, git, remote};

    fn publish(f: &Fixture, r: &Remote, caller: &str, args: Value) -> Result<Value> {
        let mut args = args;
        args["repository_id"] = json!(f.ticket().repository_id);
        f.host
            .prepare_branch_publish(caller, &args)?
            .run(&r.tools.gh)
    }
    fn refused(result: Result<Value>, reason: &str) {
        let error = format!("{:#}", result.expect_err("not refused"));
        assert!(error.contains(reason), "{error}");
    }

    #[test]
    fn one_call_opens_the_feature_branchs_pull_request_and_another_updates_it() {
        let f = fixture();
        let r = remote(&f);
        let coordinator = &f.coordinator.id;
        let args = json!({"branch": "feature/plan", "title": "Login flow", "body": "The plan"});
        let opened = publish(&f, &r, coordinator, args).unwrap();
        assert_eq!(opened["status"], "opened");
        assert_eq!(opened["number"], 45);
        assert_eq!(opened["url"], "https://github.com/allowed-org/app/pull/45");
        let created = r.github.lock().unwrap().created.clone();
        assert_eq!(created.len(), 1);
        let at =
            |flag: &str| created[0][created[0].iter().position(|a| a == flag).unwrap() + 1].clone();
        assert_eq!(
            (at("--head"), at("--base")),
            ("feature/plan".into(), "main".into())
        );

        let args = json!({"branch": "feature/plan", "title": "Login flow, v2"});
        let updated = publish(&f, &r, coordinator, args).unwrap();
        assert_eq!(updated["status"], "updated");
        assert_eq!(updated["url"], "https://github.com/allowed-org/app/pull/45");
        let github = r.github.lock().unwrap();
        assert_eq!(github.created.len(), 1);
        let edit: Vec<&str> = github.edited[0].iter().map(String::as_str).collect();
        assert_eq!(
            edit,
            [
                "pr",
                "edit",
                "45",
                "--repo",
                "github.com/allowed-org/app",
                "--title",
                "Login flow, v2"
            ]
        );
        // Nothing reached Git: no push, no fetch.
        assert!(github.git.is_empty());
    }

    #[test]
    fn a_forks_pull_request_from_a_branch_of_the_same_name_is_left_alone() {
        let f = fixture();
        let r = remote(&f);
        r.github.lock().unwrap().fork_prs = vec![("feature/plan".into(), "main".into(), 7)];
        let args = json!({"branch": "feature/plan", "title": "Login flow", "body": "The plan"});
        let opened = publish(&f, &r, &f.coordinator.id, args).unwrap();
        assert_eq!(opened["status"], "opened");
        assert_eq!(opened["number"], 45);
        let args = json!({"branch": "feature/plan", "title": "Login flow, v2"});
        let updated = publish(&f, &r, &f.coordinator.id, args).unwrap();
        assert_eq!(updated["number"], 45);
        let github = r.github.lock().unwrap();
        assert_eq!(github.created.len(), 1);
        assert!(github.edited.iter().all(|edit| edit[2] == "45"));
    }

    #[test]
    fn refusals_send_nothing() {
        let mut f = fixture();
        let r = remote(&f);
        let coordinator = &f.coordinator.id;
        let with = |extra: Value| {
            let mut args = json!({"title": "Plan", "body": "The plan"});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            args
        };
        refused(
            publish(
                &f,
                &r,
                coordinator,
                with(json!({"branch": "main", "base": "feature/plan"})),
            ),
            "main is protected",
        );
        refused(
            publish(
                &f,
                &r,
                coordinator,
                with(json!({"branch": "feature/plan", "base": "feature/plan"})),
            ),
            "a pull request needs two branches",
        );
        // Other spellings of a protected branch that `gh` or GitHub could resolve.
        for branch in ["allowed-org:main", "refs/heads/main"] {
            refused(
                publish(
                    &f,
                    &r,
                    coordinator,
                    with(json!({"branch": branch, "base": "maintenance"})),
                ),
                "is not a valid branch name",
            );
        }
        refused(
            publish(
                &f,
                &r,
                coordinator,
                json!({"branch": "feature/plan", "body": "The plan"}),
            ),
            "give its title",
        );
        // GitHub's own refusal is passed on.
        r.github.lock().unwrap().create_error =
            Some("No commits between main and feature/plan".into());
        refused(
            publish(&f, &r, coordinator, with(json!({"branch": "feature/plan"}))),
            "No commits between main and feature/plan",
        );
        // A repository the project does not use.
        let elsewhere = f.home.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        git(&elsewhere, &["init", "-q", "-b", "main"]);
        git(
            &elsewhere,
            &["commit", "-q", "--allow-empty", "-m", "start"],
        );
        let other = f.host.create_project("Other").unwrap();
        let repository = (f.host)
            .attach_repository(&other.id, elsewhere.to_str().unwrap(), "main")
            .unwrap();
        let mut args = with(json!({"branch": "feature/plan"}));
        args["repository_id"] = json!(repository.id);
        let coordinator = f.coordinator.id.clone();
        refused(
            f.host
                .prepare_branch_publish(&coordinator, &args)
                .map(|_| Value::Null),
            "does not use repository",
        );
        let github = r.github.lock().unwrap();
        assert!(github.edited.is_empty());
        assert_eq!(
            github.created.len(),
            1,
            "only the create GitHub refused was sent"
        );
    }

    #[test]
    fn only_the_coordinator_publishes_a_branch() {
        let f = fixture();
        let r = remote(&f);
        let args = json!({"branch": "feature/plan", "title": "Plan", "body": "B"});
        refused(
            publish(&f, &r, &f.implementer.id, args),
            "Only the project coordinator",
        );
        assert!(r.github.lock().unwrap().created.is_empty());
    }
}
