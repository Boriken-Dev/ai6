# `ai6-api` — API header

Provider kinds as Guatiao traits and the values their slots carry. `#![forbid(unsafe_code)]`.
Depends on `guatiao` (feature `provider`), `coqui-acp-api`, `coqui-builder`, `serde` and `serde_json`.

Features: `handler-terminal` (adds `coqui-acp-harness` and the `handler_terminal` module), `test-support`
(`OpaqueJson::of(serde_json::Value)` and `OpaqueJson::json()`, for a test that writes JSON by hand), `source-http`
(adds `ureq`, `url` and the `source_http` module; `ai6`'s `http` feature turns it on).

| Module | Kind (`name =`) | Items |
| --- | --- | --- |
| `source` | `ai6_source` | `Source`, `SourceItem`, `SourcePoll`, `SourceBatch`, `SourceFacts` |
| `source_http` (feature `source-http`) | | `SourceHttp`, `Vendor`, `Response`, `client_config`, `endpoint_url`, `https_page`, `same_origin`, `read_json`, `next_link`, `paginate`, `settled_batch`, `encode_segment`, `retry_wait`, `header`, `failure`, `bad_value` |
| `tracker` | `ai6_tracker` | `Tracker`, `TrackerCapabilities`, `TrackerIssue`, `Reply*`, `Tracker*`, `Source*` read types |
| `safehouse` | `ai6_safehouse`, `ai6_safehouse_run` | `SafeHouseProvider`, `SafeHouseRun`, `SafeHouseSpec` and the values of its slots |
| `account` | `ai6_account_provider`, `ai6_account_host`, `ai6_egress` | `Ai6AccountProvider`, `AccountHost`, `Egress`, `NativeAccountProvider`, `NoAccountHost`, `AccountHostContext`, `HttpRequest`, `HttpResponse`, `HttpHeader` |
| `terminal` | `ai6_agent_terminal`, `ai6_terminal_run` | `AgentTerminal`, `TerminalRun`, `Spec`, `ExitInfo`, `JsonLines`, `StreamLine`, `TerminalOutputLimits`, `strip_controls`, `exit_code_text`, `READ_TIMED_OUT`, `STREAM_COLS` |
| `handler_terminal` (feature `handler-terminal`) | | `TerminalSpawn`, `Link`, `child_environment` |
| crate root | | `Limit` (a count or a number of bytes, or no bound), `OpaqueJson` (a pass-through external payload), and the spelling of a lifted bound: `NO_BOUND`, `NO_BOUND_LABEL`, `is_no_bound`, `unbounded_in` |

The `Terminal` provider kind (`ai6_terminal`), which starts a `Spec` and answers a `TerminalRun`, stays in `ai6`
(`ai6::directorates::q::terminal`), which re-exports everything above that is a terminal item, `Limit`, `OpaqueJson`
and `TerminalOutputLimits` at the paths they always had.

`source_http` is the HTTP layer of the GitHub, GitLab and Jira Sources (`ai6::source_http`). A provider validates its
root with `endpoint_url(setting, text)` (`https`, or `http` on loopback only) and its board with `https_page(text)`,
builds its `ureq` config with `client_config(timeout)` and wraps the system network's agent in
`SourceHttp::new(agent, Vendor { name, user_agent, default_wait_secs, remaining_header, reset_header })`.
`send(method, url, query, headers, body)` answers whatever status came (the body is serialized as JSON);
`check(response, describe)` accepts 2xx, records a 429's wait (`Retry-After` seconds, else `default_wait_secs`, at least
1) and maps any other status through the vendor's table or a default naming the vendor and status; `poll(run)` turns a
recorded 429 into `SourceBatch::rate_limited(wait)`; `unsupported(what, can)` and `bad_value(msg)` build standard
provider errors; `quota_exhausted` and `quota_reset` read the vendor's quota headers. `read_json::<T>(response)` decodes
a typed body, `next_link(header)` returns the first `rel` containing `next` of an RFC 8288 `Link` header (commas inside
targets and quoted parameters, a `rel` listing several relations, quoted or bare), `same_origin(candidate, api)` keeps
pagination on the API origin, `paginate(max_pages, first, read)` drives cursor or offset paging, `link_pages(...)`
follows same-origin `Link: rel="next"` pages until `max_pages`, exhausted quota or `keep_going`, `settled_batch(...)`
retries a filled settling margin and advances the cursor monotonically, and `encode_segment` percent-encodes a path
segment. Each provider keeps only its own status table and pagination parameters.

`handler_terminal` is the terminal a Claude Code or Codex handler starts its harness through, one JSON value per
line. `TerminalSpawn { terminal: Object<dyn AgentTerminal>, environment, limits: TerminalOutputLimits, link:
Arc<Link>, launch_environment }` is a `coqui_acp_harness::process::Spawn`: it starts the launch's program through
the terminal, reads its output through `JsonLines` (controls removed, a broken line joined) and drops the echo of
each JSON line written to it, so the driver reads only the program's own lines. `launch_environment` says whether the
launch's own `env`, `clear_env` and `remove_env` are applied to `environment` (`child_environment(run, launch)`), or
`environment` is the program's whole environment as it stands. `Link::default()` is what the Run keeps of the
terminal: `kill()` ends the program and everything it started, `rebuilt: AtomicBool` says whether the line read last
was rebuilt from the terminal's rendering rather than read as written, and `last: Mutex<Vec<u8>>` is its text.

`Ai6AccountProvider` is coqui-acp's `AccountProvider` (`coqui-acp-api`, same requests and answers) with
`host: Object<dyn AccountHost>` appended to `login`, `renew`, `watch`, `usage`, `models` and `signed_in`;
`describe`, `offers` and `provides` are unchanged. `AccountHost::context() -> AccountHostContext`
(`station`; `operation`, `pool`, `account`, `run`, `agent`, `egress` when the call has them; built with
`AccountHostContext::new(station).pool(..)...`), `egress(id) -> Object<dyn Egress>`,
`secret(name) -> Secret<String>` (a `#[sensitive]` slot: the answer is wiped when dropped); a lookup the host does not
allow is `GUATIAO_ERR_NOT_FOUND`, refusal and absence alike. The Station's host (`ai6::station::account_host`) answers
`egress` for `""` or the context's own `egress` only, and `secret` for a secret the call's own account record references
(by its name or by the credential key that reads it). `Egress::fetch(HttpRequest { method, url, headers, body }) -> HttpResponse { status, headers,
body }`. `NativeAccountProvider(Box<dyn AccountProvider>)` wraps a coqui-acp provider and drops `host`;
`NoAccountHost::object(context)` is a host that carries `context` and answers `NOT_FOUND` to both lookups.

Slot order is the ABI: a slot is appended with a default body, never reordered. The kinds as
data for providers in other languages are in `crates/ai6/kinds.json`.
