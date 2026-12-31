// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The sign-ins a Station can run for a person who is somewhere else, as each account provider describes them.
//!
//! Nothing here names a service: a harness's methods are the ones its account provider lists for the login a pool of it
//! keeps, and every other provider's are the ones that make a kind of account it keeps.

use coqui_acp_api::{ASK, AccountKindInfo, LoginMethodInfo, USER_CODE};
use guatiao::Value;
use guatiao::schema::SchemaRef;

use crate::directorates::m::provider_secrets::in_place;
use crate::directorates::q::harness_accounts;
use crate::providers::{SignInEntry, SignInServiceName};
use crate::station::plugins::Plugins;
use crate::station::renewer::Harness;
use crate::wire::sign_in::{NOT_INSTALLED, SignInKeeps};

/// The handlers that take an account of a kind some provider keeps.
const HANDLERS: [&str; 2] = ["claude", "codex"];

/// Why a method cannot be run for a person who is somewhere else.
const NEEDS_A_BROWSER_HERE: &str = "this way works only in a browser on the Station's own computer";

/// How an account of `kind` that `method` made is kept. A key the person types, which its service does not renew, is a
/// secret like any other; what a service made, or renews, is the provider's to keep whole.
pub(crate) fn keeps(kind: &AccountKindInfo, method: &LoginMethodInfo) -> SignInKeeps {
    // A provider lists no step for a form that takes the key itself; one that exchanges what is typed lists `ask`.
    if kind.key && !kind.renews && method.steps.is_empty() {
        SignInKeeps::Secret
    } else {
        SignInKeeps::SignIn
    }
}

/// Whether `method` is only questions, which can be answered from anywhere whatever its provider says.
fn only_asks(method: &LoginMethodInfo) -> bool {
    method.steps.iter().all(|step| step == ASK)
}

fn entry(method: &LoginMethodInfo, handlers: Vec<String>, keeps: SignInKeeps) -> SignInEntry {
    let asks = |inputs: &Value| {
        let inputs = in_place(inputs);
        SchemaRef::new(&inputs).is_some_and(|schema| schema.fields().next().is_some())
    };
    SignInEntry {
        id: method.id.clone(),
        title: method.title.clone(),
        description: method.description.clone(),
        steps: method.steps.clone(),
        inputs: asks(&method.inputs)
            .then(|| guatiao_serde::SerdeValue::from(method.inputs.clone())),
        kind: method.produces.clone(),
        handlers,
        keeps,
        service: None,
        unavailable: (!method.remote && !only_asks(method))
            .then(|| NEEDS_A_BROWSER_HERE.to_owned()),
    }
}

/// The sign-ins of the harness whose service is `id`, when its login is one a pool keeps; `found` says whether its
/// program is on this host. One that shows a code to confirm comes first: nothing has to be pasted back.
pub(crate) fn of_harness(id: &str, found: bool) -> Vec<SignInEntry> {
    let Some(harness) = Harness::named(id) else {
        return Vec::new();
    };
    let mut methods = harness.methods();
    methods.sort_by_key(|method| !method.steps.iter().any(|step| step == USER_CODE));
    methods
        .iter()
        .map(|method| {
            let mut entry = entry(
                method,
                vec![harness.handler().to_owned()],
                SignInKeeps::Login,
            );
            if harness.handler() != id {
                entry.service = Some(SignInServiceName {
                    id: id.to_owned(),
                    title: harness.title().to_owned(),
                });
            }
            if !found {
                entry.unavailable = Some(NOT_INSTALLED.to_owned());
            }
            entry
        })
        .collect()
}

/// The sign-ins of the account provider `id`; none for one whose offers cannot be read, and for a script, which is
/// never handed a sign-in.
pub(crate) fn of_provider(plugins: &Plugins, id: &str) -> Vec<SignInEntry> {
    if plugins.is_script(id) {
        return Vec::new();
    }
    let Ok(offer) = plugins
        .account_provider(id, None)
        .map_err(|error| error.to_string())
        .and_then(|provider| {
            provider
                .offers()
                .map_err(|error| error.message().to_owned())
        })
    else {
        return Vec::new();
    };
    let mut found: Vec<SignInEntry> = offer
        .logins
        .iter()
        .filter_map(|method| {
            let kind = offer.kind(&method.produces)?;
            let handlers: Vec<String> = HANDLERS
                .into_iter()
                .filter(|handler| {
                    // A kind whose settings pick its standards may be for either.
                    kind.provides.is_empty()
                        || harness_accounts::accepts(handler, &kind.provides).is_ok()
                })
                .map(str::to_owned)
                .collect();
            (!handlers.is_empty()).then(|| entry(method, handlers, keeps(kind, method)))
        })
        .collect();
    found.sort_by_key(|entry| !entry.steps.iter().any(|step| step == USER_CODE));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(entries: &[SignInEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.id.as_str()).collect()
    }

    #[test]
    fn a_harness_offers_its_own_methods_with_the_code_to_confirm_first() {
        let codex = of_harness("codex", true);
        assert_eq!(
            codex[0].steps,
            ["open_url", "user_code"],
            "{:?}",
            ids(&codex)
        );
        assert!(codex.iter().all(|entry| entry.keeps == SignInKeeps::Login));
        assert!(codex.iter().all(|entry| entry.unavailable.is_none()));
        assert!(
            !ids(&codex).contains(&"access-token"),
            "another kind than the login a pool keeps"
        );
        assert_eq!(ids(&of_harness("claude", true)), ["subscription"]);
        assert!(of_harness("acp", true).is_empty());
    }

    #[test]
    fn grok_is_offered_under_its_own_name_for_the_pools_of_the_acp_handler() {
        let grok = of_harness("grok", true);
        assert!(!grok.is_empty());
        assert_eq!(grok[0].steps, ["open_url", "user_code"]);
        assert!(grok[0].unavailable.is_none());
        for entry in &grok {
            assert_eq!(entry.handlers, ["acp"]);
            assert_eq!(entry.keeps, SignInKeeps::Login);
            let service = entry.service.as_ref().expect("its own service");
            assert_eq!(
                (service.id.as_str(), service.title.as_str()),
                ("grok", "Grok")
            );
        }
        assert!(
            of_harness("codex", true)
                .iter()
                .all(|entry| entry.service.is_none())
        );
    }

    #[test]
    fn a_harness_whose_program_is_not_here_says_so() {
        for entry in of_harness("codex", false) {
            assert_eq!(entry.unavailable.as_deref(), Some(NOT_INSTALLED));
        }
    }

    #[test]
    fn a_provider_s_offers_say_where_each_can_be_run_and_how_it_is_kept() {
        let plugins = Plugins::from_registry(guatiao::library::Registry::new(
            "ai6-offers",
            env!("CARGO_PKG_VERSION"),
        ));
        let by = |provider: &str| of_provider(&plugins, provider);
        let anthropic = by(harness_accounts::ANTHROPIC_ACCOUNTS);
        assert_eq!(anthropic[0].keeps, SignInKeeps::Secret);
        assert_eq!(anthropic[0].handlers, ["claude"]);
        assert!(anthropic[0].unavailable.is_none());
        let gateway = by(harness_accounts::GATEWAY_ACCOUNTS);
        assert_eq!(gateway[0].keeps, SignInKeeps::Secret);
        assert_eq!(gateway[0].handlers, ["claude", "codex"]);
        assert!(
            gateway[0].unavailable.is_none(),
            "a form can be filled from anywhere"
        );
        // The page of a LiteLLM sign-in comes back to a port of the machine that asked for it.
        let litellm = by("litellm_accounts");
        let page = litellm
            .iter()
            .find(|entry| entry.steps.iter().any(|step| step == "open_url"))
            .expect("a sign-in with a page");
        assert!(
            page.unavailable
                .as_deref()
                .is_some_and(|why| why == NEEDS_A_BROWSER_HERE)
        );
        assert_eq!(page.keeps, SignInKeeps::SignIn);
        assert!(
            by("openwebui_accounts")
                .iter()
                .all(|entry| { entry.keeps == SignInKeeps::SignIn && entry.unavailable.is_none() })
        );
        plugins.pretend_script("litellm_accounts");
        assert!(
            by("litellm_accounts").is_empty(),
            "a script is never handed a sign-in"
        );
    }
}
