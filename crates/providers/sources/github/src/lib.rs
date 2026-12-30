// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `ai6-source-github`: the `github` provider. As a Source it lists the open issues (and
//! pull requests) of one repository that carry the configured labels; as a Tracker it reads,
//! comments on, labels, closes and creates issues of that repository. Requests are blocking;
//! the host calls them off its async runtime.

#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

ai6::guatiao::providers!(Github);

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ai6::guatiao::library::ProviderError;
use ai6::guatiao::{FromValue, Provider, Schema, Status, ToValue};
use ai6::source_http::{
    self, SourceHttp, Vendor, encode_segment, failure, header, next_link, read_json,
};
use ai6::wire::times::moment;
use ai6::{
    IssueSpec, LANDING_CLOSED_COMPLETED, LANDING_COMMIT, LANDING_MERGED_PULL, LandedAnswer,
    LandedRequest, Landing, PostedComment, Reply, ReplyBatch, ReplyPoll, Source, SourceBatch,
    SourceFacts, SourceItem, SourcePoll, TargetAnswer, TargetKind, TargetLookup, Tracker,
    TrackerCapabilities, TrackerIssue, TrackerLink, TrackerPost, TrackerUpdate, settled_cursor,
};
use serde::{Deserialize, Serialize};
use url::Url;

/// The provider ID an Operation names under `sources`.
pub const PROVIDER_ID: &str = "github";

/// The REST API version asked for. Creating an issue under `2022-11-28` answers `Deprecation`
/// with a sunset of 2028-03-10; this one answers the same fields less the singular `assignee`.
const API_VERSION: &str = "2026-03-10";

/// The `Accept` of the API's JSON, and of a file's own text.
const JSON_ACCEPT: &str = "application/vnd.github+json";
const RAW_ACCEPT: &str = "application/vnd.github.raw+json";

// What starts the ID of a review comment, whose numbers are not the conversation comments'.
use ai6::REVIEW_REPLY_PREFIX as REVIEW_ID_PREFIX;

/// The `per_page` of a request that asks for one item only: a probe that reads whether something is
/// there, or the one pull request of a branch.
const ONE_PER_PAGE: &str = "1";

/// What marks a comment the provider posted, whoever the token turns out to be.
const MARKER_PREFIX: &str = "<!-- ai6:";

/// One instance's settings, from `[operation.<id>.sources.<name>]`.
///
/// The Station reads its own keys (`provider`, `intake`, `interval_secs`, the status maps and
/// what Agents may touch) and passes the rest here.
#[derive(Debug, Clone, ToValue, FromValue, Schema)]
#[map(crate = ::ai6::guatiao, deny_unknown_fields)]
pub struct Settings {
    /// `owner/name`; a bare string under `sources` is this value.
    #[schema(title = "Repository")]
    #[map(default)]
    repo: String,
    /// Another spelling of `repo`, which a bare string under `sources` is; set at most one.
    #[schema(title = "Target")]
    target: Option<String>,
    /// An issue needs every one of these labels to become a Mission.
    #[schema(title = "Intake labels")]
    #[map(default = vec!["ai6:ready".to_owned()])]
    labels: Vec<String>,
    /// Only issues assigned to this login, when set.
    #[schema(title = "Assignee")]
    assignee: Option<String>,
    /// The environment variable holding the token; the token itself is never configured.
    #[schema(
        title = "Token variable",
        format = "credential-variable:GITHUB_TOKEN,GH_TOKEN,GITHUB_ENTERPRISE_TOKEN,GH_ENTERPRISE_TOKEN",
        secret_name
    )]
    #[map(default = "GITHUB_TOKEN".to_owned())]
    token_env: String,
    /// The REST API root; `https`, or `http` on a loopback address.
    #[schema(title = "API address", destination)]
    #[map(default = "https://api.github.com".to_owned())]
    api_url: String,
    /// A PEM file of certificate authorities to trust besides the public roots, by absolute path.
    /// A set one is reported: more authorities can then vouch for this service.
    #[schema(title = "Certificate authorities", destination)]
    ca_file: Option<PathBuf>,
    /// Seconds one request may take. 0 is refused.
    #[schema(title = "A request may take", format = "seconds")]
    #[map(default = 30)]
    request_timeout_secs: u64,
    /// Seconds to wait before the next poll when a rate-limit refusal names no `Retry-After`. 0
    /// is refused.
    #[schema(title = "A refusal that names no wait waits", format = "seconds")]
    #[map(default = 60)]
    rate_limit_wait_secs: u64,
    /// Issues asked for per page. 0 is refused.
    #[schema(title = "Issues per page")]
    #[map(default = 100)]
    page_size: u32,
    /// Pages one poll reads at most. 0 is refused.
    #[schema(title = "Pages per poll")]
    #[map(default = 5)]
    max_pages: u64,
    /// Seconds a poll searches behind the cursor, for an issue the listing showed after a newer
    /// one. 0 searches from the cursor.
    #[schema(title = "Search behind the cursor by", format = "seconds")]
    #[map(default = 60)]
    settling_secs: u64,
    /// GitHub logins besides the issue's author and the associations below whose comments
    /// may answer a question.
    #[schema(title = "People who may answer")]
    #[map(default)]
    reply_authors: Vec<String>,
    /// `author_association` values whose comments may answer a question.
    #[schema(title = "Associations that may answer")]
    #[map(default = ["OWNER", "MEMBER", "COLLABORATOR"].map(str::to_owned).to_vec())]
    reply_associations: Vec<String>,
    /// Read the line comments of pull requests' reviews as replies, and find a pull request by
    /// its head branch. Off, only the conversation's comments are read.
    #[schema(title = "Read review comments")]
    #[map(default = true)]
    review_comments: bool,
    /// Skip review comments written by the token's own login, taking them for the Agent's own.
    /// Off, the token's review comments count when its login may answer.
    #[schema(title = "Skip the token's own review comments")]
    #[map(default = true)]
    ignore_own_review_comments: bool,
    /// Pull requests one landing check reads at most, when it asks whether an issue's change is
    /// already on a branch. 0 is refused.
    #[schema(title = "Pull requests a landing check reads")]
    #[map(default = 10)]
    landed_reads: u64,
    /// How long, in seconds, the repository's labels and settings are remembered.
    #[schema(title = "Remember the repository for", format = "seconds")]
    #[map(default = 600)]
    capability_ttl_secs: u64,
    /// The page people read the issues on as a board, such as a Projects board; the repository's
    /// own issues page when unset. `https`.
    #[schema(title = "Board address")]
    board_url: Option<String>,
}

/// GitHub issues as an AI6 Source and Tracker.
#[derive(Debug, Provider)]
#[provider(
    Source,
    Tracker,
    id = "github",
    name = "GitHub issues",
    config = Settings,
    crate = ::ai6::guatiao
)]
pub struct Github {
    settings: Settings,
    api: Url,
    http: SourceHttp,
    /// The repository-level capabilities and when they were read.
    capabilities: Mutex<Option<(Instant, TrackerCapabilities)>>,
    /// The token's own login, once asked for: `Some(None)` when GitHub gave none.
    login: Mutex<Option<Option<String>>>,
}

impl Github {
    /// Builds the provider from the instance's settings.
    ///
    /// # Errors
    ///
    /// Returns a message for an unknown key, a malformed repository name or an insecure
    /// API address.
    pub fn new(mut settings: Settings) -> Result<Self, String> {
        if let Some(target) = settings.target.take() {
            if !settings.repo.is_empty() {
                return Err("set `repo` or `target`, not both".to_owned());
            }
            settings.repo = target;
        }
        let valid_part = |part: &str| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        match settings.repo.split_once('/') {
            Some((owner, name)) if valid_part(owner) && valid_part(name) => {}
            _ => return Err("repo must be `owner/name`".to_owned()),
        }
        if settings.token_env.trim().is_empty() {
            return Err("token_env must name an environment variable".to_owned());
        }
        let api = Url::parse(settings.api_url.trim_end_matches('/'))
            .map_err(|e| format!("api_url: {e}"))?;
        let loopback = matches!(api.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if api.scheme() != "https" && !(api.scheme() == "http" && loopback) {
            return Err("api_url must be https (http only on a loopback address)".to_owned());
        }
        if let Some(board) = &settings.board_url {
            https_page(board).map_err(|e| format!("board_url: {e}"))?;
        }
        for (name, zero) in [
            ("request_timeout_secs", settings.request_timeout_secs == 0),
            ("rate_limit_wait_secs", settings.rate_limit_wait_secs == 0),
            ("page_size", settings.page_size == 0),
            ("max_pages", settings.max_pages == 0),
            ("landed_reads", settings.landed_reads == 0),
        ] {
            if zero {
                return Err(format!("{name} must be at least 1"));
            }
        }
        let config = ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(settings.request_timeout_secs)))
            .max_redirects(0)
            .http_status_as_error(false)
            .build();
        // The system's proxy and trust; `ca_file` adds a deployment's own authorities to the trust.
        let network = match &settings.ca_file {
            Some(ca_file) => ai6::http::Network::trusting_file(ca_file)?,
            None => ai6::http::Network::system(),
        };
        let http = SourceHttp::new(
            network.agent(config),
            Vendor {
                name: "GitHub",
                user_agent: "ai6-source-github",
                default_wait_secs: settings.rate_limit_wait_secs,
                remaining_header: Some("x-ratelimit-remaining"),
                reset_header: Some("x-ratelimit-reset"),
            },
        );
        Ok(Self {
            settings,
            api,
            http,
            capabilities: Mutex::new(None),
            login: Mutex::new(None),
        })
    }

    /// The site the API address belongs to: github.com for the public API, the host of a GitHub
    /// Enterprise `.../api/v3` root; none for any other root, or one not served over `https`.
    fn web_origin(&self) -> Option<String> {
        let origin = match self.api.path().trim_end_matches('/') {
            "" if self.api.host_str() == Some("api.github.com") => "https://github.com".to_owned(),
            "/api/v3" => {
                format!("{}://{}", self.api.scheme(), self.api.host_str()?)
                    + &self
                        .api
                        .port()
                        .map(|port| format!(":{port}"))
                        .unwrap_or_default()
            }
            _ => return None,
        };
        (self.api.scheme() == "https").then_some(origin)
    }

    /// The repository's issues page on the web.
    fn issues_page(&self) -> Option<String> {
        self.web_origin()
            .map(|origin| format!("{origin}/{}/issues", self.settings.repo))
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.api.as_str().trim_end_matches('/'))
    }

    fn token(&self) -> Option<String> {
        std::env::var(&self.settings.token_env)
            .ok()
            .filter(|token| !token.trim().is_empty())
    }

    /// One request, answered with whatever status GitHub gave. Reads go without a token when
    /// none is set (public repositories); any other method needs one.
    fn send<B: Serialize + ?Sized>(
        &self,
        method: &str,
        url: &str,
        query: &[(&str, String)],
        body: Option<&B>,
    ) -> Result<source_http::Response, ProviderError> {
        self.send_as(JSON_ACCEPT, method, url, query, body)
    }

    /// [`Github::send`] asking for the representation `accept` names.
    fn send_as<B: Serialize + ?Sized>(
        &self,
        accept: &str,
        method: &str,
        url: &str,
        query: &[(&str, String)],
        body: Option<&B>,
    ) -> Result<source_http::Response, ProviderError> {
        let mut headers = vec![
            ("Accept", accept.to_owned()),
            ("X-GitHub-Api-Version", API_VERSION.to_owned()),
        ];
        match self.token() {
            Some(token) => headers.push(("Authorization", format!("Bearer {token}"))),
            None if method != "GET" => {
                return Err(failure(&format!(
                    "no token: set the environment variable {}",
                    self.settings.token_env
                )));
            }
            None => {}
        }
        self.http.send(method, url, query, &headers, body)
    }

    /// One request whose status must be a success.
    fn call<B: Serialize + ?Sized>(
        &self,
        method: &str,
        url: &str,
        query: &[(&str, String)],
        body: Option<&B>,
    ) -> Result<source_http::Response, ProviderError> {
        let response = self.send(method, url, query, body)?;
        self.check(&response)?;
        Ok(response)
    }

    fn get(
        &self,
        url: &str,
        query: &[(&str, String)],
    ) -> Result<source_http::Response, ProviderError> {
        self.call("GET", url, query, None::<&()>)
    }

    fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        query: &[(&str, String)],
    ) -> Result<T, ProviderError> {
        read_json(self.get(url, query)?)
    }

    fn check(&self, response: &source_http::Response) -> Result<(), ProviderError> {
        let status = response.status().as_u16();
        let headers = response.headers();
        match status {
            200..=299 => Ok(()),
            429 => {
                let wait = self.http.rate_limited(headers);
                Err(failure(&format!(
                    "GitHub rate limit reached; retry after {wait}s"
                )))
            }
            403 if self.http.quota_exhausted(headers) => Err(failure(&format!(
                "GitHub rate limit exhausted; the quota resets at {}",
                self.http
                    .quota_reset(headers)
                    .and_then(|at| at.parse().ok())
                    .map_or_else(|| "a time it does not say".to_owned(), moment)
            ))),
            401 | 403 => Err(failure(&format!(
                "GitHub refused the token in {}",
                self.settings.token_env
            ))),
            // A private repository answers 404, not 401, to a request with no token.
            404 if self.token().is_none() => Err(failure(&format!(
                "GitHub does not show this repository or issue without a token: \
                 set the environment variable {}",
                self.settings.token_env
            ))),
            404 => Err(failure(
                "GitHub does not show this repository or issue to the token",
            )),
            410 => Err(failure("GitHub has issues disabled for this repository")),
            422 => Err(failure("GitHub rejected the request as invalid")),
            other => Err(failure(&format!("GitHub answered status {other}"))),
        }
    }

    fn issues_url(&self) -> String {
        self.endpoint(&format!("/repos/{}/issues", self.settings.repo))
    }

    /// The issue number of `item`, which must name this instance's repository.
    fn number(&self, item: &str) -> Result<u64, ProviderError> {
        let (repo, number) = item
            .rsplit_once('#')
            .ok_or_else(|| bad_value(&format!("{item:?} is not an issue ID like owner/name#1")))?;
        let number = number
            .parse::<u64>()
            .map_err(|_| bad_value(&format!("{item:?} has no issue number")))?;
        if !repo.eq_ignore_ascii_case(&self.settings.repo) {
            return Err(bad_value(&format!(
                "foreign item {item:?}: this instance serves {}",
                self.settings.repo
            )));
        }
        Ok(number)
    }

    fn issue_url(&self, number: u64) -> String {
        format!("{}/{number}", self.issues_url())
    }

    fn repo_capabilities(&self) -> Result<TrackerCapabilities, ProviderError> {
        let ttl = Duration::from_secs(self.settings.capability_ttl_secs);
        if let Ok(cache) = self.capabilities.lock()
            && let Some((at, capabilities)) = cache.as_ref()
            && at.elapsed() < ttl
        {
            return Ok(capabilities.clone());
        }
        let response = self.get(
            &self.endpoint(&format!("/repos/{}", self.settings.repo)),
            &[],
        )?;
        let scopes = response
            .headers()
            .get("x-oauth-scopes")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let repo: RepoDto = read_json(response)?;
        let archived = repo.archived.unwrap_or(false);
        let visibility = match repo.private {
            Some(true) => "private",
            Some(false) => "public",
            None => "unknown",
        };
        let mut labels = Vec::new();
        let mut url = self.endpoint(&format!("/repos/{}/labels", self.settings.repo));
        let mut first = true;
        for _ in 0..self.settings.max_pages {
            let response = self.get(
                &url,
                &if first {
                    vec![("per_page", self.settings.page_size.to_string())]
                } else {
                    Vec::new()
                },
            )?;
            first = false;
            let next = next_link(header(response.headers(), "link"))
                .filter(|next| same_origin(next, &self.api));
            let page: Vec<LabelDto> = read_json(response)?;
            labels.extend(page.into_iter().map(|label| label.name));
            match next {
                Some(next) => url = next,
                None => break,
            }
        }
        let writes = !archived && token_writes(scopes.as_deref(), visibility);
        let capabilities = TrackerCapabilities {
            comment: writes,
            edit_comment: writes,
            labels,
            free_labels: false,
            transitions: Vec::new(),
            assign: writes,
            close: writes,
            create: writes && repo.has_issues.unwrap_or(true),
            issue_types: Vec::new(),
            priorities: Vec::new(),
            children: "sub_issues".to_owned(),
            links: Vec::new(),
            replies: true,
            visibility: visibility.to_owned(),
            markers: true,
        };
        if let Ok(mut cache) = self.capabilities.lock() {
            *cache = Some((Instant::now(), capabilities.clone()));
        }
        Ok(capabilities)
    }

    /// The login the token belongs to, read once; `None` when GitHub does not say.
    fn token_login(&self) -> Option<String> {
        let mut known = self.login.lock().ok()?;
        known
            .get_or_insert_with(|| {
                self.get_json::<UserDto>(&self.endpoint("/user"), &[])
                    .ok()
                    .map(|user| user.login)
            })
            .clone()
    }

    /// The issue behind `number`, for the author rule of repliers.
    fn author_of(&self, number: u64) -> Option<String> {
        self.get_json::<IssueAuthorDto>(&self.issue_url(number), &[])
            .ok()?
            .user
            .map(|user| user.login)
    }

    fn unsupported(what: &str, can: &str) -> ProviderError {
        ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            &format!("GitHub cannot {what}; it can {can}"),
        )
    }
}

impl TryFrom<Settings> for Github {
    type Error = ProviderError;

    fn try_from(settings: Settings) -> Result<Self, Self::Error> {
        Self::new(settings).map_err(|e| ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, &e))
    }
}

impl Github {
    /// The issues changed since `since`, oldest change first, and whether more remain past the
    /// pages one poll reads.
    fn changed_issues(
        &self,
        since: Option<&str>,
    ) -> Result<(Vec<SourceItem>, bool), ProviderError> {
        let mut query = vec![
            ("state", "open".to_owned()),
            ("sort", "updated".to_owned()),
            ("direction", "asc".to_owned()),
            ("per_page", self.settings.page_size.to_string()),
        ];
        if !self.settings.labels.is_empty() {
            query.push(("labels", self.settings.labels.join(",")));
        }
        if let Some(assignee) = &self.settings.assignee {
            query.push(("assignee", assignee.clone()));
        }
        if let Some(since) = since {
            query.push(("since", since.to_owned()));
        }

        let mut items = Vec::new();
        let mut url = self.issues_url();
        let mut first = true;
        let mut more = false;
        for _ in 0..self.settings.max_pages {
            let response = self.get(&url, if first { &query } else { &[] })?;
            first = false;
            let next = next_link(header(response.headers(), "link"))
                .filter(|next| same_origin(next, &self.api));
            let exhausted = self.http.quota_exhausted(response.headers());
            let page: Vec<IssueDto> = read_json(response)?;
            items.extend(
                page.into_iter()
                    .map(|issue| item_of(&self.settings.repo, issue)),
            );
            more = next.is_some();
            match next {
                Some(next) if !exhausted => url = next,
                _ => break,
            }
        }
        Ok((items, more))
    }
}

impl Github {
    /// A file or directory of the repository by its path, `None` when the repository has none
    /// there. `raw` asks for a file's text, not the listing's JSON.
    fn contents(&self, path: &str, raw: bool) -> Result<Option<String>, ProviderError> {
        let url = self.endpoint(&format!("/repos/{}/contents/{path}", self.settings.repo));
        let accept = if raw { RAW_ACCEPT } else { JSON_ACCEPT };
        let response = self.send_as(accept, "GET", &url, &[], None::<&()>)?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        self.check(&response)?;
        response
            .into_body()
            .read_to_string()
            .map(Some)
            .map_err(|e| failure(&format!("could not read {path}: {e}")))
    }
}

impl Source for Github {
    fn issue_templates(&self) -> Result<Vec<String>, ProviderError> {
        let mut templates = Vec::new();
        let url = self.endpoint(&format!(
            "/repos/{}/contents/.github/ISSUE_TEMPLATE",
            self.settings.repo
        ));
        let response = self.send_as(JSON_ACCEPT, "GET", &url, &[], None::<&()>)?;
        if response.status().as_u16() != 404 {
            self.check(&response)?;
            let listing: Vec<ContentEntryDto> = read_json(response)?;
            let files = listing.into_iter().filter_map(|entry| {
                (entry.kind == "file" && entry.path.to_ascii_lowercase().ends_with(".md"))
                    .then_some(entry.path)
            });
            for path in files {
                templates.extend(self.contents(&path, true)?);
            }
        }
        templates.extend(self.contents(".github/ISSUE_TEMPLATE.md", true)?);
        Ok(templates)
    }

    fn poll(&self, request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        self.http.clear_rate_limit();
        self.changed_batch(request)
            .or_else(|error| match self.http.take_rate_limit() {
                None => Err(error),
                Some(wait) => Ok(SourceBatch::rate_limited(wait)),
            })
    }

    fn board_url(&self) -> Result<Option<String>, ProviderError> {
        Ok(self
            .settings
            .board_url
            .clone()
            .or_else(|| self.issues_page()))
    }

    fn facts(&self) -> Result<SourceFacts, ProviderError> {
        let mut hosts: Vec<String> = self
            .api
            .host_str()
            .map(str::to_lowercase)
            .into_iter()
            .collect();
        hosts.push("github.com".to_owned());
        let mut credential_variables = vec![self.settings.token_env.clone()];
        credential_variables.extend(CLI_TOKEN_VARIABLES.map(str::to_owned));
        credential_variables.sort();
        credential_variables.dedup();
        Ok(SourceFacts {
            web: self
                .web_origin()
                .map(|origin| format!("{origin}/{}", self.settings.repo)),
            project: None,
            intake_labels: self.settings.labels.clone(),
            hosts,
            credential_variables,
        })
    }
}

impl Github {
    /// The items that changed since the request's cursor; a rate limit is an error here.
    fn changed_batch(&self, request: SourcePoll) -> Result<SourceBatch, ProviderError> {
        let since = request.cursor.as_deref().map(|cursor| {
            settled_cursor(cursor, self.settings.settling_secs).unwrap_or_else(|| cursor.to_owned())
        });
        let (mut items, more) = self.changed_issues(since.as_deref())?;
        // Pages filled by what the margin repeats would keep every poll from what follows them.
        if more
            && since != request.cursor
            && !items
                .iter()
                .any(|item| Some(item.updated.as_str()) > request.cursor.as_deref())
        {
            items = self.changed_issues(request.cursor.as_deref())?.0;
        }
        // What the margin repeats is older than the cursor, which never moves back for it.
        let cursor = items
            .iter()
            .map(|item| item.updated.clone())
            .chain(request.cursor)
            .max();
        Ok(SourceBatch {
            items,
            cursor,
            retry_after_secs: None,
        })
    }
}

/// The variables the `gh` command line tool reads its token from, beside the one configured.
const CLI_TOKEN_VARIABLES: [&str; 4] = [
    "GITHUB_TOKEN",
    "GH_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "GH_ENTERPRISE_TOKEN",
];

impl Github {
    fn listed<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        query: &[(&str, String)],
    ) -> Result<Vec<T>, ProviderError> {
        let mut url = url.to_owned();
        let mut first = true;
        let mut items = Vec::new();
        for _ in 0..self.settings.max_pages {
            let response = self.get(&url, if first { query } else { &[] })?;
            first = false;
            let next = next_link(header(response.headers(), "link"))
                .filter(|next| same_origin(next, &self.api));
            items.extend(read_json::<Vec<T>>(response)?);
            match next {
                Some(next) => url = next,
                None => break,
            }
        }
        Ok(items)
    }

    /// The pull requests the issue's timeline names that were merged into `branch` and close
    /// the issue by their title or body, or by being the commit that closed it.
    fn merged_pulls(&self, number: u64, branch: &str) -> Result<Vec<Landing>, ProviderError> {
        let repo = &self.settings.repo;
        let events: Vec<TimelineEventDto> = self.listed(
            &format!("{}/timeline", self.issue_url(number)),
            &[("per_page", self.settings.page_size.to_string())],
        )?;
        let closed_by: Option<String> = events
            .iter()
            .filter(|event| event.event.as_deref() == Some("closed"))
            .find_map(|event| event.commit_id.clone());
        let mut pulls: Vec<u64> = Vec::new();
        for event in &events {
            let Some(issue) = event
                .source
                .as_ref()
                .and_then(|source| source.issue.as_ref())
            else {
                continue;
            };
            let ours = issue
                .repository
                .as_ref()
                .is_some_and(|found| found.full_name.eq_ignore_ascii_case(repo));
            if event.event.as_deref() == Some("cross-referenced")
                && issue.pull_request.is_some()
                && ours
                && !pulls.contains(&issue.number)
            {
                pulls.push(issue.number);
            }
        }
        let mut found = Vec::new();
        for pull in pulls.into_iter().take(self.settings.landed_reads as usize) {
            let read: PullDto =
                self.get_json(&self.endpoint(&format!("/repos/{repo}/pulls/{pull}")), &[])?;
            if read.merged_at.is_none() || read.base.name != branch {
                continue;
            }
            let says = ai6::closes_issue(
                &format!(
                    "{}
{}",
                    read.title.as_deref().unwrap_or_default(),
                    read.body.as_deref().unwrap_or_default()
                ),
                repo,
                number,
            );
            let closed = closed_by
                .as_deref()
                .is_some_and(|sha| read.merge_commit_sha.as_deref() == Some(sha));
            if says || closed {
                found.push(Landing {
                    proof: LANDING_MERGED_PULL.to_owned(),
                    reference: format!("{repo}#{pull}"),
                    url: read.html_url,
                    detail: format!(
                        "pull request {pull} was merged into {branch}{}",
                        read.merged_at
                            .as_deref()
                            .map(|at| format!(" at {at}"))
                            .unwrap_or_default()
                    ),
                });
            }
        }
        Ok(found)
    }

    /// The commits of `branch` since the issue was made whose message says it closes the issue.
    fn closing_commits(
        &self,
        number: u64,
        branch: &str,
        since: Option<&str>,
    ) -> Result<Vec<Landing>, ProviderError> {
        let repo = &self.settings.repo;
        let mut query = vec![
            ("sha", branch.to_owned()),
            ("per_page", self.settings.page_size.to_string()),
        ];
        if let Some(since) = since {
            query.push(("since", since.to_owned()));
        }
        let commits: Vec<CommitDto> =
            self.listed(&self.endpoint(&format!("/repos/{repo}/commits")), &query)?;
        Ok(commits
            .into_iter()
            .filter(|commit| ai6::closes_issue(&commit.commit.message, repo, number))
            .take(1)
            .map(|commit| Landing {
                proof: LANDING_COMMIT.to_owned(),
                detail: format!(
                    "commit {} on {branch}: {}",
                    commit.sha.chars().take(12).collect::<String>(),
                    commit.commit.message.lines().next().unwrap_or_default()
                ),
                reference: commit.sha,
                url: commit.html_url,
            })
            .collect())
    }
}

impl Tracker for Github {
    fn capabilities(&self, item: Option<String>) -> Result<TrackerCapabilities, ProviderError> {
        let mut capabilities = self.repo_capabilities()?;
        if let Some(item) = item {
            let number = self.number(&item)?;
            let probe = self.call(
                "GET",
                &format!("{}/sub_issues", self.issue_url(number)),
                &[("per_page", ONE_PER_PAGE.to_owned())],
                None::<&()>,
            );
            if probe.is_err() {
                capabilities.children = "none".to_owned();
            }
        }
        Ok(capabilities)
    }

    fn issue(&self, item: String) -> Result<TrackerIssue, ProviderError> {
        let number = self.number(&item)?;
        let issue: IssueDto = self.get_json(&self.issue_url(number), &[])?;
        Ok(issue_of(&self.settings.repo, issue))
    }

    fn replies(&self, request: ReplyPoll) -> Result<ReplyBatch, ProviderError> {
        let wanted: Vec<u64> = request
            .items
            .iter()
            .map(|item| self.number(item))
            .collect::<Result<_, _>>()?;
        if wanted.is_empty() {
            return Ok(ReplyBatch {
                replies: Vec::new(),
                cursor: request.since,
            });
        }
        let mut replies = Vec::new();
        let mut cursor = request.since.clone();
        let mut issue_authors: BTreeMap<u64, Option<String>> = BTreeMap::new();
        // Comments on the conversation, then the line comments of pull requests' reviews.
        let feeds = [(false, "issues/comments"), (true, "pulls/comments")];
        for (review, path) in feeds {
            if review && !self.settings.review_comments {
                continue;
            }
            let mut query = vec![
                ("sort", "updated".to_owned()),
                ("direction", "asc".to_owned()),
                ("per_page", self.settings.page_size.to_string()),
            ];
            if let Some(since) = &request.since {
                query.push(("since", since.clone()));
            }
            let mut url = self.endpoint(&format!("/repos/{}/{path}", self.settings.repo));
            let mut first = true;
            for _ in 0..self.settings.max_pages {
                let response = self.get(&url, if first { &query } else { &[] })?;
                first = false;
                let next = next_link(header(response.headers(), "link"))
                    .filter(|next| same_origin(next, &self.api));
                let page: Vec<CommentDto> = read_json(response)?;
                for comment in page {
                    if let Some(updated) = comment.updated_at.as_deref()
                        && cursor.as_deref().is_none_or(|current| updated > current)
                    {
                        cursor = Some(updated.to_owned());
                    }
                    let parent = if review {
                        comment.pull_request_url.as_deref()
                    } else {
                        comment.issue_url.as_deref()
                    };
                    let Some(number) = parent.and_then(trailing_number) else {
                        continue;
                    };
                    if !wanted.contains(&number) {
                        continue;
                    }
                    let login = comment.user.map(|user| user.login).unwrap_or_default();
                    let association = comment.author_association.as_deref().unwrap_or_default();
                    let permitted = self
                        .settings
                        .reply_associations
                        .iter()
                        .any(|allowed| allowed.eq_ignore_ascii_case(association))
                        || self
                            .settings
                            .reply_authors
                            .iter()
                            .any(|allowed| allowed.eq_ignore_ascii_case(&login))
                        || issue_authors
                            .entry(number)
                            .or_insert_with(|| self.author_of(number))
                            .as_deref()
                            .is_some_and(|author| author.eq_ignore_ascii_case(&login));
                    let id = comment.id.to_string();
                    let mut body = comment.body.unwrap_or_default();
                    // By the marker alone: the token may be a person's, whose replies count. A
                    // review comment has no marker, so the token's own are skipped by default.
                    let marked = body.contains(MARKER_PREFIX);
                    let own = marked
                        || (review
                            && self.settings.ignore_own_review_comments
                            && self
                                .token_login()
                                .is_some_and(|me| me.eq_ignore_ascii_case(&login)));
                    if review && let Some(file) = comment.path {
                        let line = comment.line.or(comment.original_line);
                        let place = match line {
                            Some(line) => format!("{file}:{line}"),
                            None => file,
                        };
                        body = format!("On {place}:\n{body}");
                    }
                    replies.push(Reply {
                        id: if review {
                            format!("{REVIEW_ID_PREFIX}{id}")
                        } else {
                            id
                        },
                        item: format!("{}#{number}", self.settings.repo),
                        author_id: login.clone(),
                        author: login,
                        permitted,
                        own,
                        body,
                        created: comment.created_at.unwrap_or_default(),
                    });
                }
                match next {
                    Some(next) => url = next,
                    None => break,
                }
            }
        }
        replies.sort_by(|a, b| a.created.cmp(&b.created));
        Ok(ReplyBatch { replies, cursor })
    }

    fn pull_for_branch(&self, branch: String) -> Result<Option<String>, ProviderError> {
        if !self.settings.review_comments || branch.trim().is_empty() {
            return Ok(None);
        }
        let owner = self.settings.repo.split('/').next().unwrap_or_default();
        let found: Vec<PullSummaryDto> = self.get_json(
            &self.endpoint(&format!("/repos/{}/pulls", self.settings.repo)),
            &[
                ("head", format!("{owner}:{branch}")),
                ("state", "open".to_owned()),
                ("per_page", ONE_PER_PAGE.to_owned()),
            ],
        )?;
        Ok(found
            .first()
            .map(|pull| format!("{}#{}", self.settings.repo, pull.number)))
    }

    fn target(&self, lookup: TargetLookup) -> Result<TargetAnswer, ProviderError> {
        if lookup.kind != TargetKind::Merge {
            return Ok(TargetAnswer::default());
        }
        let number = self.number(&lookup.target)?;
        let url = self.endpoint(&format!("/repos/{}/pulls/{number}", self.settings.repo));
        let response = self.send("GET", &url, &[], None::<&()>)?;
        // Without a token a private repository answers 404 too, so it says nothing.
        if response.status().as_u16() == 404 {
            return Ok(TargetAnswer {
                answered: self.token().is_some(),
                resolves: false,
                head: None,
            });
        }
        self.check(&response)?;
        let pull: PullHeadDto = read_json(response)?;
        Ok(TargetAnswer {
            answered: true,
            resolves: true,
            head: Some(pull.head.name),
        })
    }

    fn landed(&self, request: LandedRequest) -> Result<LandedAnswer, ProviderError> {
        let number = self.number(&request.item)?;
        let repo = self.settings.repo.clone();
        let item = format!("{repo}#{number}");
        let issue: LandedIssueDto = self.get_json(&self.issue_url(number), &[])?;
        let mut answer = LandedAnswer::default();
        if issue.state.as_deref() == Some("closed")
            && issue.state_reason.as_deref() == Some("completed")
        {
            answer.landings.push(Landing {
                proof: LANDING_CLOSED_COMPLETED.to_owned(),
                reference: item,
                url: issue.html_url,
                detail: "the issue is closed as completed".to_owned(),
            });
            return Ok(answer);
        }
        let branch = match request.branch.trim() {
            "" => match self
                .get_json::<DefaultBranchDto>(&self.endpoint(&format!("/repos/{repo}")), &[])
            {
                Ok(found) => found.default_branch,
                Err(_) => {
                    answer.unchecked = vec!["pulls".to_owned(), "commits".to_owned()];
                    return Ok(answer);
                }
            },
            named => named.to_owned(),
        };
        match self.merged_pulls(number, &branch) {
            Ok(found) => answer.landings.extend(found),
            Err(_) => answer.unchecked.push("pulls".to_owned()),
        }
        if answer.landings.is_empty() {
            match self.closing_commits(number, &branch, issue.created_at.as_deref()) {
                Ok(found) => answer.landings.extend(found),
                Err(_) => answer.unchecked.push("commits".to_owned()),
            }
        }
        Ok(answer)
    }

    fn post(&self, post: TrackerPost) -> Result<PostedComment, ProviderError> {
        let number = self.number(&post.item)?;
        if post.body.trim().is_empty() {
            return Err(bad_value(
                "the comment is empty, and GitHub refuses such a comment",
            ));
        }
        let mut body = post.body;
        let marker: String = post
            .marker
            .as_deref()
            .unwrap_or("comment")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
            .collect();
        body.push_str(&format!("\n\n{MARKER_PREFIX}{marker} -->"));
        let payload = CommentBodyRequest { body };
        let comment: PostedCommentDto = match &post.edit {
            Some(id) => {
                if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(bad_value("a comment ID is a number"));
                }
                read_json(self.call(
                    "PATCH",
                    &self.endpoint(&format!(
                        "/repos/{}/issues/comments/{id}",
                        self.settings.repo
                    )),
                    &[],
                    Some(&payload),
                )?)?
            }
            None => read_json(self.call(
                "POST",
                &format!("{}/comments", self.issue_url(number)),
                &[],
                Some(&payload),
            )?)?,
        };
        Ok(PostedComment {
            id: comment.id.to_string(),
            url: comment.html_url,
        })
    }

    fn update(&self, update: TrackerUpdate) -> Result<(), ProviderError> {
        let number = self.number(&update.item)?;
        if update.transition.is_some() {
            return Err(Self::unsupported(
                "make a workflow transition",
                "set the state to open or closed",
            ));
        }
        let base = self.issue_url(number);
        if !update.add_labels.is_empty() {
            self.call(
                "POST",
                &format!("{base}/labels"),
                &[],
                Some(&LabelsRequest {
                    labels: &update.add_labels,
                }),
            )?;
        }
        for label in &update.remove_labels {
            let mut response = self.send(
                "DELETE",
                &format!("{base}/labels/{}", encode_segment(label)),
                &[],
                None::<&()>,
            )?;
            if response.status().as_u16() == 404 {
                // A label the issue lacks is the state asked for, but a missing issue is not:
                // GitHub tells them apart only in the message.
                let answer: Option<ErrorMessageDto> = response.body_mut().read_json().ok();
                if answer.and_then(|a| a.message).as_deref() == Some("Label does not exist") {
                    continue;
                }
                return Err(failure(
                    "GitHub does not show this repository or issue to the token",
                ));
            }
            self.check(&response)?;
        }
        if !update.add_assignees.is_empty() {
            self.call(
                "POST",
                &format!("{base}/assignees"),
                &[],
                Some(&AssigneesRequest {
                    assignees: &update.add_assignees,
                }),
            )?;
        }
        if !update.remove_assignees.is_empty() {
            self.call(
                "DELETE",
                &format!("{base}/assignees"),
                &[],
                Some(&AssigneesRequest {
                    assignees: &update.remove_assignees,
                }),
            )?;
        }
        match update.state.as_deref() {
            None => {}
            Some("closed") => {
                self.call(
                    "PATCH",
                    &base,
                    &[],
                    Some(&StateUpdateRequest {
                        state: "closed",
                        state_reason: Some("completed"),
                    }),
                )?;
            }
            Some("open") => {
                self.call(
                    "PATCH",
                    &base,
                    &[],
                    Some(&StateUpdateRequest {
                        state: "open",
                        state_reason: None,
                    }),
                )?;
            }
            Some(other) => {
                return Err(bad_value(&format!(
                    "state {other:?} is not `open` or `closed`"
                )));
            }
        }
        Ok(())
    }

    fn create(&self, spec: IssueSpec) -> Result<TrackerIssue, ProviderError> {
        let capabilities = self.repo_capabilities()?;
        if !capabilities.create {
            return Err(Self::unsupported(
                "create issues here",
                "read and comment on them",
            ));
        }
        let parent = spec
            .parent
            .as_deref()
            .map(|parent| self.number(parent))
            .transpose()?;
        // A label the repository lacks would be created by GitHub: keep the ones it has.
        let labels: Vec<&str> = spec
            .labels
            .iter()
            .filter(|label| capabilities.labels.contains(label))
            .map(String::as_str)
            .collect();
        let created: IssueDto = read_json(self.call(
            "POST",
            &self.issues_url(),
            &[],
            Some(&CreateIssueRequest {
                title: &spec.title,
                body: &spec.body,
                labels,
            }),
        )?)?;
        let created_id = created.id;
        let mut issue = issue_of(&self.settings.repo, created);
        if let (Some(parent), Some(id)) = (parent, created_id) {
            let attached = self.call(
                "POST",
                &format!("{}/sub_issues", self.issue_url(parent)),
                &[],
                Some(&SubIssueRequest { sub_issue_id: id }),
            );
            // Sub-issues are not on every plan; the issue exists either way and the caller
            // links it by reference when it has no parent.
            if attached.is_ok() {
                issue.parent = Some(format!("{}#{parent}", self.settings.repo));
            }
        }
        Ok(issue)
    }

    fn link(&self, link: TrackerLink) -> Result<(), ProviderError> {
        self.number(&link.from)?;
        Err(Self::unsupported(
            "link issues",
            "name an issue in a comment, which GitHub turns into a link",
        ))
    }
}

#[derive(Deserialize)]
struct RepoDto {
    archived: Option<bool>,
    private: Option<bool>,
    has_issues: Option<bool>,
}

#[derive(Deserialize)]
struct LabelDto {
    name: String,
}

#[derive(Deserialize)]
struct UserDto {
    login: String,
}

#[derive(Deserialize)]
struct ContentEntryDto {
    path: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct IssueAuthorDto {
    user: Option<UserDto>,
}

#[derive(Deserialize)]
struct IssueDto {
    id: Option<u64>,
    number: u64,
    title: String,
    body: Option<String>,
    state: Option<String>,
    html_url: Option<String>,
    user: Option<UserDto>,
    labels: Option<Vec<LabelDto>>,
    assignees: Option<Vec<UserDto>>,
    parent_issue_url: Option<String>,
    updated_at: String,
}

#[derive(Deserialize)]
struct CommentDto {
    id: u64,
    issue_url: Option<String>,
    pull_request_url: Option<String>,
    user: Option<UserDto>,
    author_association: Option<String>,
    body: Option<String>,
    path: Option<String>,
    line: Option<u64>,
    original_line: Option<u64>,
    created_at: Option<String>,
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct PostedCommentDto {
    id: u64,
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct PullSummaryDto {
    number: u64,
}

#[derive(Deserialize)]
struct PullHeadDto {
    head: PullHeadRefDto,
}

#[derive(Deserialize)]
struct PullHeadRefDto {
    #[serde(rename = "ref")]
    name: String,
}

#[derive(Deserialize)]
struct LandedIssueDto {
    state: Option<String>,
    state_reason: Option<String>,
    html_url: Option<String>,
    created_at: Option<String>,
}

#[derive(Deserialize)]
struct DefaultBranchDto {
    default_branch: String,
}

#[derive(Deserialize)]
struct TimelineEventDto {
    event: Option<String>,
    commit_id: Option<String>,
    source: Option<TimelineSourceDto>,
}

#[derive(Deserialize)]
struct TimelineSourceDto {
    issue: Option<TimelineIssueDto>,
}

#[derive(Deserialize)]
struct TimelineIssueDto {
    number: u64,
    pull_request: Option<TimelinePullDto>,
    repository: Option<TimelineRepositoryDto>,
}

#[derive(Deserialize)]
struct TimelinePullDto {}

#[derive(Deserialize)]
struct TimelineRepositoryDto {
    full_name: String,
}

#[derive(Deserialize)]
struct PullDto {
    title: Option<String>,
    body: Option<String>,
    html_url: Option<String>,
    merged_at: Option<String>,
    merge_commit_sha: Option<String>,
    base: PullBaseDto,
}

#[derive(Deserialize)]
struct PullBaseDto {
    #[serde(rename = "ref")]
    name: String,
}

#[derive(Deserialize)]
struct CommitDto {
    sha: String,
    html_url: Option<String>,
    commit: CommitBodyDto,
}

#[derive(Deserialize)]
struct CommitBodyDto {
    message: String,
}

#[derive(Deserialize)]
struct ErrorMessageDto {
    message: Option<String>,
}

#[derive(Serialize)]
struct CommentBodyRequest {
    body: String,
}

#[derive(Serialize)]
struct LabelsRequest<'a> {
    labels: &'a [String],
}

#[derive(Serialize)]
struct AssigneesRequest<'a> {
    assignees: &'a [String],
}

#[derive(Serialize)]
struct StateUpdateRequest {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    state_reason: Option<&'static str>,
}

#[derive(Serialize)]
struct CreateIssueRequest<'a> {
    title: &'a str,
    body: &'a str,
    labels: Vec<&'a str>,
}

#[derive(Serialize)]
struct SubIssueRequest {
    sub_issue_id: u64,
}

/// Whether a classic token's scopes (the `X-OAuth-Scopes` header) let it write to a repository
/// of this visibility: `repo`, or `public_repo` for a public one. A response with no such header
/// (a fine-grained token or an app) does not say, so it is taken to write.
fn token_writes(scopes: Option<&str>, visibility: &str) -> bool {
    let Some(scopes) = scopes else {
        return true;
    };
    scopes
        .split(',')
        .map(str::trim)
        .any(|scope| scope == "repo" || (scope == "public_repo" && visibility == "public"))
}

/// The number at the end of an API URL such as `.../issues/12`.
fn trailing_number(url: &str) -> Option<u64> {
    url.trim_end_matches('/').rsplit('/').next()?.parse().ok()
}

fn issue_of(repo: &str, issue: IssueDto) -> TrackerIssue {
    let native_id = issue.id.map(|id| id.to_string()).unwrap_or_default();
    let state = issue.state.clone().unwrap_or_else(|| "open".to_owned());
    let assignees = issue
        .assignees
        .as_ref()
        .map(|people| people.iter().map(|person| person.login.clone()).collect())
        .unwrap_or_default();
    let parent = issue
        .parent_issue_url
        .as_deref()
        .and_then(trailing_number)
        .map(|number| format!("{repo}#{number}"));
    let item = item_of(repo, issue);
    TrackerIssue {
        id: item.id,
        native_id,
        title: item.title,
        body: item.body,
        state,
        labels: item.labels,
        assignees,
        url: item.url,
        updated: item.updated,
        parent,
        author_id: item.author,
        priority: None,
        code: item.code,
        code_tag: item.code_tag,
    }
}

fn bad_value(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
}

fn item_of(repo: &str, issue: IssueDto) -> SourceItem {
    let number = issue.number;
    SourceItem {
        id: format!("{repo}#{number}"),
        title: issue.title,
        body: issue.body.unwrap_or_default(),
        url: issue.html_url,
        labels: issue
            .labels
            .map(|labels| labels.into_iter().map(|label| label.name).collect())
            .unwrap_or_default(),
        author: issue.user.map(|user| user.login),
        updated: issue.updated_at,
        code: Some(number.to_string()),
        code_tag: Some("gh".to_owned()),
        event: None,
    }
}

/// Pagination links must stay on the API origin, so the token is never sent elsewhere.
fn same_origin(candidate: &str, api: &Url) -> bool {
    Url::parse(candidate).is_ok_and(|url| url.origin() == api.origin())
}

/// Checks that a configured page is a plain `https` address with a host and no credentials.
fn https_page(text: &str) -> Result<(), String> {
    let url = Url::parse(text).map_err(|error| error.to_string())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("must be an https address without credentials".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    trait FromText: Sized {
        fn from_settings(text: &str) -> Result<Self, String>;
    }

    impl FromText for Github {
        fn from_settings(text: &str) -> Result<Self, String> {
            Github::new(ai6::provider_settings::settings_from_text(
                ai6::bootstrap::format::Format::Toml,
                text,
            )?)
        }
    }

    #[test]
    fn every_setting_that_names_a_variable_is_marked_as_naming_a_secret() {
        use ai6::guatiao::Schema as _;
        use ai6::guatiao::schema::{inline_refs, read::SchemaRef};
        let schema = inline_refs(&Settings::schema().unwrap()).unwrap();
        let fields = |wanted: &dyn Fn(&ai6::guatiao::schema::read::FieldRef<'_>) -> bool| {
            SchemaRef::new(&schema)
                .unwrap()
                .fields()
                .filter(|field| wanted(field))
                .map(|field| field.key().to_owned())
                .collect::<Vec<_>>()
        };
        let marked = fields(&|field| field.is_secret_name());
        assert_eq!(marked, ["token_env"]);
        let variables = fields(&|field| {
            field
                .format()
                .is_some_and(|format| format.starts_with("credential-variable"))
        });
        assert_eq!(marked, variables);
    }

    #[test]
    fn a_changed_address_or_authority_is_one_for_the_token() {
        use ai6::guatiao::schema::{destinations_changed, inline_refs, read::SchemaRef};
        use ai6::guatiao::{Schema as _, Value};
        let settings = |text: &str| {
            let text = format!("repo = \"o/n\"\ntoken_env = \"A_TOKEN\"\n{text}");
            ai6::provider_settings::settings_from_text::<Value>(
                ai6::bootstrap::format::Format::Toml,
                &text,
            )
            .unwrap()
        };
        let schema = inline_refs(&Settings::schema().unwrap()).unwrap();
        let stored = settings("api_url = \"https://forge.example\"");
        let changed = |text: &str| -> Vec<(String, Option<String>)> {
            destinations_changed(
                SchemaRef::new(&schema).unwrap(),
                &settings(text),
                &stored,
                "<redacted>",
            )
            .unwrap()
            .into_iter()
            .map(|bound| (bound.key, bound.by))
            .collect()
        };
        let by = |setting: &str| vec![("token_env".to_owned(), Some(setting.to_owned()))];
        assert!(changed("api_url = \"https://forge.example\"\npage_size = 7").is_empty());
        assert_eq!(
            changed("api_url = \"https://other.example\""),
            by("api_url")
        );
        assert_eq!(
            changed("api_url = \"https://forge.example\"\nca_file = \"/etc/other.pem\""),
            by("ca_file")
        );
    }

    #[test]
    fn the_facts_name_the_page_the_labels_the_hosts_and_the_credential_variables() {
        let facts = |text: &str| Github::from_settings(text).unwrap().facts().unwrap();
        let public = facts("repo = \"o/n\"");
        assert_eq!(public.web.as_deref(), Some("https://github.com/o/n"));
        assert_eq!(public.intake_labels, ["ai6:ready"]);
        assert!(public.hosts.contains(&"api.github.com".to_owned()));
        assert!(public.hosts.contains(&"github.com".to_owned()));
        for name in ["GITHUB_TOKEN", "GH_TOKEN", "GH_ENTERPRISE_TOKEN"] {
            assert!(
                public.credential_variables.iter().any(|v| v == name),
                "{name}"
            );
        }
        let own = facts(
            "repo = \"o/own\"
labels = [\"go\"]
token_env = \"OWN_TOKEN\"
             api_url = \"https://ghe.example/api/v3/\"",
        );
        assert_eq!(own.web.as_deref(), Some("https://ghe.example/o/own"));
        assert_eq!(own.intake_labels, ["go"]);
        assert!(own.credential_variables.contains(&"OWN_TOKEN".to_owned()));
        assert!(own.hosts.contains(&"ghe.example".to_owned()));
        for odd in ["https://proxy.example/github", "http://127.0.0.1:1/api/v3"] {
            let odd = facts(&format!(
                "repo = \"o/odd\"
api_url = \"{odd}\""
            ));
            assert_eq!(
                odd.web, None,
                "no page for an unknown root or without https"
            );
        }
    }

    #[test]
    fn link_headers_yield_the_next_page() {
        let header = r#"<https://api.github.com/x?page=2>; rel="next", <https://api.github.com/x?page=9>; rel="last""#;
        assert_eq!(
            next_link(Some(header)).as_deref(),
            Some("https://api.github.com/x?page=2")
        );
        assert_eq!(next_link(Some(r#"<https://a/x>; rel="last""#)), None);
        assert_eq!(next_link(None), None);
        assert_eq!(
            next_link(Some(
                include_str!("../tests/fixtures/issues_page2.link").trim()
            ))
            .as_deref(),
            Some(
                "https://api.github.com/repositories/1/issues?state=open&sort=updated&direction=asc&per_page=1&labels=ai6%3Aready&after=Y3Vyc29yOnYyOpLPAAABoZfTLlDPAAAAAW6BOcY%3D&page=3"
            ),
            "next, not prev, though the host sends both"
        );
    }

    #[test]
    fn settings_reject_unknown_keys_bad_repos_and_insecure_apis() {
        assert!(Github::from_settings("repo = \"o/r\"").is_ok());
        assert!(Github::from_settings("target = \"o/r\"").is_ok());
        assert!(Github::from_settings("repo = \"o/r\"\nlabel = \"x\"").is_err());
        assert!(Github::from_settings("repo = \"nope\"").is_err());
        assert!(Github::from_settings("repo = \"o/../r\"").is_err());
        assert!(Github::from_settings("repo = \"o/r\"\napi_url = \"http://example.com\"").is_err());
        assert!(Github::from_settings("repo = \"o/r\"\napi_url = \"http://127.0.0.1:9\"").is_ok());
    }

    #[test]
    fn the_board_is_the_issues_page_unless_the_settings_name_another() {
        let board = |text: &str| Github::from_settings(text).unwrap().board_url().unwrap();
        assert_eq!(
            board("repo = \"o/r\"").as_deref(),
            Some("https://github.com/o/r/issues")
        );
        assert_eq!(
            board(
                "repo = \"o/r\"
api_url = \"https://ghe.example:8443/api/v3/\""
            )
            .as_deref(),
            Some("https://ghe.example:8443/o/r/issues")
        );
        assert_eq!(
            board(
                "repo = \"o/r\"
board_url = \"https://github.com/orgs/o/projects/3\""
            )
            .as_deref(),
            Some("https://github.com/orgs/o/projects/3")
        );
        assert_eq!(
            board(
                "repo = \"o/r\"
api_url = \"https://proxy.example/github\""
            ),
            None,
            "a root that is not GitHub's names no web page"
        );
        assert_eq!(
            board(
                "repo = \"o/r\"
api_url = \"http://127.0.0.1:9\""
            ),
            None
        );
        for bad in ["http://github.com/o", "nope", "https://u:p@github.com/o"] {
            assert!(
                Github::from_settings(&format!(
                    "repo = \"o/r\"
board_url = \"{bad}\""
                ))
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn pagination_never_leaves_the_api_origin() {
        let api = Url::parse("https://api.github.com").unwrap();
        assert!(same_origin("https://api.github.com/repos?page=2", &api));
        assert!(!same_origin("https://evil.example/repos?page=2", &api));
    }
}
