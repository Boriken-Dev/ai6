//! What a Desk checks before it begins: tools, elevation, repositories, skills.

use super::*;

impl Desk {
    /// Lists the tools served at `url` for `token` and refuses when the call fails or a tool
    /// she is started with is not among them.
    pub(super) async fn check_tools(&self, url: &str, token: &str) -> Result<(), String> {
        let Some(tools) = self.tools.clone() else {
            return Ok(());
        };
        let (url, token) = (url.to_owned(), token.to_owned());
        let listed = tokio::task::spawn_blocking(move || tools.list(&url, &token))
            .await
            .map_err(|error| error.to_string())?;
        match listed {
            Err(fault) => Err(fault.reason()),
            Ok(names) => {
                let missing: Vec<&str> = REQUIRED_TOOLS
                    .iter()
                    .copied()
                    .filter(|tool| !names.iter().any(|name| name == tool))
                    .collect();
                if missing.is_empty() {
                    Ok(())
                } else {
                    Err(ToolsFault::Missing(missing.join(", ")).reason())
                }
            }
        }
    }

    /// Whether the Station runs elevated, asked once; an error counts as elevated.
    pub(super) fn elevated(&self) -> bool {
        *self
            .elevation
            .get_or_init(|| (self.elevated)().unwrap_or(true))
    }

    /// Refuses every job on an elevated Station unless `assistant.allow_elevated` is set.
    pub(super) fn check_elevation(&self) -> Result<(), String> {
        if !self.elevated() || self.state.current().roster.assistant().allow_elevated() {
            return Ok(());
        }
        Err(
            "this Station runs elevated (as root or with an administrator's elevated token) \
             and assistant.allow_elevated is false, so Moneypenny does not run here"
                .to_owned(),
        )
    }

    /// Checks `facts.assistant.beside_local_missions` against the Station's effective policy.
    pub(super) fn check_beside_missions(&self) -> Result<(), String> {
        let Some(finding) = self
            .state
            .config
            .effective_policy()
            .judge_beside_local_missions((self.beside_missions)())
        else {
            return Ok(());
        };
        if finding.response == crate::directorates::m::policies::OnUnmet::Refuse {
            return Err(format!("{} {BESIDE_MISSIONS}", finding.refusal_line()));
        }
        (self.log)(&finding.line());
        Ok(())
    }

    /// Refuses a job naming a repository this Station's own roster does not give: the person's
    /// personal repository filled in for `person_id`, the shared repositories of the groups the
    /// job names (`groups`, none when it names none) and the organisation's, and a commit only
    /// to a shared one under the group it names. Universal Exports' word is not taken for where a
    /// person's work goes.
    pub(super) fn check_repositories(&self, job: &AssistantJob) -> Result<(), String> {
        let state = self.state.current();
        let settings = state.roster.assistant();
        let person = job.person_id.as_deref().unwrap_or_default();
        let groups = job.groups.as_deref().unwrap_or_default();
        let personal = || -> Result<Option<String>, String> { settings.personal_repo_for(person) };
        let shared = |name: &str| {
            settings
                .shared_named(name, groups)
                .map(|repo| repo.repo().to_owned())
        };
        let refused = |what: &str| {
            Err(format!(
                "{what} is not one this Station's roster ([assistant]) gives, so nothing was done"
            ))
        };
        if let Some(workspace) = &job.workspace {
            if personal()?.as_deref() != Some(workspace.personal.as_str()) {
                return refused("the person's repository");
            }
            for (name, repo) in &workspace.shared {
                if shared(name).as_deref() != Some(repo.as_str()) {
                    return refused(&format!("shared repository {name:?}"));
                }
            }
        }
        if let Some(commit) = &job.commit
            && shared(&commit.group).as_deref() != Some(commit.repo.as_str())
        {
            return refused("the commit's repository");
        }
        Ok(())
    }

    /// Refuses a job giving a skill this Station's own roster does not give its person: one
    /// outside the catalog (`[assistant] skills`), or one a table of the person or of a group
    /// the job names leaves out ([`AssistantSettings::skills_for`]); a job with no `person_id`
    /// is given none. Universal Exports' word is not taken for what she may load.
    ///
    /// [`AssistantSettings::skills_for`]: crate::directorates::m::assistant::AssistantSettings::skills_for
    pub(super) fn check_skills(&self, job: &AssistantJob) -> Result<(), String> {
        if job.skills.is_empty() {
            return Ok(());
        }
        let state = self.state.current();
        let settings = state.roster.assistant();
        let given = match job.person_id.as_deref() {
            Some(person) => settings.skills_for(person, job_groups(job, settings)?),
            None => Vec::new(),
        };
        match job.skills.iter().find(|skill| !given.contains(skill)) {
            Some(skill) => Err(format!(
                "skill {skill:?} is not one this Station's roster ([assistant] skills) gives the \
                 person, so nothing was done"
            )),
            None => Ok(()),
        }
    }
}
