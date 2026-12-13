# `ai6-api` — API header

Provider kinds as Guatiao traits and the values their slots carry. `#![forbid(unsafe_code)]`.
Depends on `guatiao` (feature `provider`), `coqui-acp-api` and `serde`.

| Module | Kind (`name =`) | Items |
| --- | --- | --- |
| `source` | `ai6_source` | `Source`, `SourceItem`, `SourcePoll`, `SourceBatch` |
| `tracker` | `ai6_tracker` | `Tracker`, `TrackerCapabilities`, `TrackerIssue`, `Reply*`, `Tracker*`, `Source*` read types |
| `safehouse` | `ai6_safehouse`, `ai6_safehouse_run` | `SafeHouseProvider`, `SafeHouseRun`, `SafeHouseSpec` and the values of its slots |
| `account` | `ai6_account_provider`, `ai6_account_host`, `ai6_egress` | `Ai6AccountProvider`, `AccountHost`, `Egress`, `NativeAccountProvider`, `NoAccountHost`, `AccountHostContext`, `HttpRequest`, `HttpResponse`, `HttpHeader` |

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
