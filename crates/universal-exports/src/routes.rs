//! The Gateway's HTTP routes.

use super::*;

/// The routes that write secrets, which need a build with the Station's sealing (`cli`).
fn secret_routes() -> Router<Gateway> {
    Router::new()
        .route("/v1/user/secrets", get(secrets::list))
        .route("/v1/user/secrets/requests", post(secrets::request))
        .route("/v1/user/secrets/requests/{id}", get(secrets::answer))
        .route(
            "/v1/user/secret-prompts/device",
            get(secret_prompts::device_nonce).post(secret_prompts::certify_device),
        )
        .route(
            "/v1/user/secret-prompts/trust",
            get(secret_prompts::prompt_trust),
        )
        .route("/v1/user/secret-prompts", get(secret_prompts::wanted))
        .route(
            "/v1/user/runs/{run_id}/secret-prompts",
            get(secret_prompts::view),
        )
        .route(
            "/v1/user/runs/{run_id}/secret-prompts/claim",
            post(secret_prompts::claim),
        )
        .route(
            "/v1/user/runs/{run_id}/secret-prompts/release",
            post(secret_prompts::release),
        )
        .route(
            "/v1/user/runs/{run_id}/secret-prompts/{request_id}/answer",
            post(secret_prompts::answer),
        )
}

impl Gateway {
    /// Returns the Axum service for the Station channel, browser attach and terminal sockets.
    /// Building it starts nothing: see [`start`](Self::start).
    pub fn router(self) -> Router {
        let max_frame_bytes = self.config.limits.max_frame_bytes;
        #[cfg(test)]
        self.router_builds
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let own_origin = self
            .pages_config
            .as_ref()
            .is_some_and(|config| config.origin.is_some());
        let pages = (self.pages.is_some() && !own_origin)
            .then(|| Router::new().nest("/pages", moneypenny::pages::pages_router()));
        let base = Router::new()
            .route(
                "/v1/station/assistant/pages/{digest}/{*path}",
                axum::routing::put(moneypenny::page_tools::upload)
                    .layer(axum::extract::DefaultBodyLimit::disable()),
            )
            .route(
                "/v1/station/assistant/pages/{digest}/done",
                post(moneypenny::page_tools::done),
            )
            .route("/v1/user/pages", get(moneypenny::page_tools::list))
            .route(
                "/v1/user/pages/{id}",
                axum::routing::delete(moneypenny::page_tools::delete),
            )
            .route(
                "/v1/user/pages/{id}/open",
                post(moneypenny::page_tools::open),
            )
            .route(
                "/v1/user/pages/{id}/surface",
                get(moneypenny::page_tools::surface),
            )
            .route(
                "/v1/user/pages/{id}/feeds/allow",
                post(moneypenny::page_tools::allow_feeds),
            )
            .route(
                "/v1/user/pages/{id}/feeds/{name}",
                get(moneypenny::page_tools::feed),
            )
            .route(
                "/v1/user/pages/{id}/remember",
                post(moneypenny::page_tools::remember),
            )
            .route(
                "/v1/user/pages/{id}/replacement",
                post(moneypenny::page_tools::replacement),
            )
            .route(
                "/v1/user/pages/{id}/shares",
                axum::routing::put(moneypenny::page_tools::share),
            )
            .route(
                "/v1/user/pages/{id}/public",
                axum::routing::put(moneypenny::page_tools::public),
            );
        let router = Router::new()
            .route("/health", get(health))
            .route("/ready", get(ready))
            .route("/v1/board", get(board))
            .route("/v1/stations", get(stations))
            .route(
                "/v1/user/stations/{station_id}/settings",
                get(get_user_station_settings).put(put_user_station_settings),
            )
            .route("/v1/missions", get(missions))
            .route("/v1/runs/{run_id}", get(filed_run))
            .route("/v1/missions/search", get(search::search))
            .route(
                "/v1/user/operations/{operation_id}/missions/backfill",
                post(backfill_missions),
            )
            .route(
                "/v1/missions/{id}/products",
                get(compartments::mission_products),
            )
            .route("/v1/missions/{id}/reports", get(reports::of_mission))
            .route("/v1/reports", get(reports::list).post(reports::file))
            .route("/v1/reports/clearances", get(reports::clearances))
            .route(
                "/v1/reports/clearances/{subject}",
                axum::routing::put(reports::grant).delete(reports::revoke),
            )
            .route("/v1/reports/sources/{key}", get(reports::source))
            .route(
                "/v1/reports/{id}",
                get(reports::show)
                    .put(reports::change)
                    .delete(reports::forget),
            )
            .route("/v1/reports/{id}/versions", get(reports::versions))
            .route("/v1/reports/{id}/document", get(reports::document))
            .route("/v1/reports/import", post(reports::import))
            .route(
                "/v1/reports/{id}/reopen",
                post(reports::reopen),
            )
            .route(
                "/v1/reports/{id}/markings",
                axum::routing::put(reports::mark),
            )
            .route(
                "/v1/reports/{id}/assessment",
                axum::routing::put(reports::assess),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions",
                post(create_user_mission),
            )
            .route(
                "/v1/user/operations/{operation_id}/mission-proposals",
                get(list_user_mission_proposals),
            )
            .route(
                "/v1/user/operations/{operation_id}/placement-preview",
                get(placement_preview),
            )
            .route(
                "/v1/user/operations/{operation_id}/mission-proposals/{proposal_id}/approve",
                post(approve_user_mission_proposal),
            )
            .route(
                "/v1/user/operations/{operation_id}/mission-proposals/{proposal_id}/reject",
                post(reject_user_mission_proposal),
            )
            .route(
                "/v1/user/operations/{operation_id}/source-item",
                get(source_reads::item),
            )
            .route(
                "/v1/user/operations/{operation_id}/source-items",
                get(source_reads::items),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/issues",
                get(issues::list).post(issues::link),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/issues/{reference}",
                axum::routing::delete(issues::unlink),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/issues/{reference}/accept",
                post(issues::accept),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/issues/{reference}/comments",
                post(issues::comment),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/issues/{reference}/update",
                post(issues::update),
            )
            .route(
                "/v1/user/operations/{operation_id}/issues",
                post(issues::create),
            )
            .route(
                "/v1/user/operations/{operation_id}/issue-proposals",
                get(issues::proposals),
            )
            .route(
                "/v1/user/operations/{operation_id}/issue-proposals/{id}",
                get(issues::proposal),
            )
            .route(
                "/v1/user/operations/{operation_id}/issue-proposals/{id}/approve",
                post(issues::approve),
            )
            .route(
                "/v1/user/operations/{operation_id}/issue-proposals/{id}/reject",
                post(issues::reject),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs",
                get(held::list),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs/summary",
                get(held::summary),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs/{key}/release",
                post(held::release),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs/{key}/refuse",
                post(held::refuse),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs/{key}/confirm",
                post(held::confirm),
            )
            .route(
                "/v1/user/operations/{operation_id}/source-items/{report_id}/follow-up",
                post(source_follow_up::follow_up),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/reviews",
                get(reviews::list),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/reviews/{gate}/overrule",
                post(reviews::overrule),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/reviews/document",
                get(reviews::document),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/brief",
                get(documents::brief),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/runs/{run_id}/document",
                get(documents::run_report),
            )
            .route(
                "/v1/user/operations/{operation_id}/held-briefs/{key}/document",
                get(held::document),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/document",
                get(green_ink::document),
            )
            .route(
                "/v1/user/operations/{operation_id}/agent-roles",
                get(list_user_agent_roles),
            )
            .route(
                "/v1/user/operations/{operation_id}/agent-role-form",
                get(user_agent_role_form),
            )
            .route(
                "/v1/user/operations/{operation_id}/agent-roles/{role_id}",
                axum::routing::put(put_user_agent_role).delete(delete_user_agent_role),
            )
            .route(
                "/v1/user/operations/{operation_id}/agents",
                get(agents::list),
            )
            .route(
                "/v1/user/operations/{operation_id}/agents/scorecard",
                get(agents::scorecard),
            )
            .route(
                "/v1/user/operations/{operation_id}/trial-suites",
                get(trials::list).post(trials::put),
            )
            .route(
                "/v1/user/operations/{operation_id}/trials",
                post(trials::queue),
            )
            .route(
                "/v1/user/operations/{operation_id}/agents/{agent}/hold",
                axum::routing::delete(agents::lift_hold),
            )
            .route(
                "/v1/user/operations/{operation_id}/agents/{agent}/clearance",
                axum::routing::put(agents::lower).delete(agents::restore),
            )
            .route(
                "/v1/user/operations/{operation_id}/quarantine",
                get(list_user_quarantines),
            )
            .route(
                "/v1/user/operations/{operation_id}/quarantine/{agent_id}",
                post(quarantine_user_agent),
            )
            .route(
                "/v1/user/operations/{operation_id}/quarantine/{agent_id}/release",
                post(quarantines::release_operation),
            )
            .route("/v1/user/quarantine", get(quarantines::list_all))
            .route(
                "/v1/user/quarantine/{agent_id}/release",
                post(quarantines::release_all),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}",
                axum::routing::delete(purge::delete_mission),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/delete",
                post(purge::delete_missions),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/purge",
                post(purge::purge_missions),
            )
            .route("/v1/user/runs/{run_id}", axum::routing::delete(purge::delete_run))
            .route(
                "/v1/operations/{operation_id}/missions/{mission_id}",
                get(mission_detail),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/actions",
                post(controls::request_control),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/settle",
                post(orders::settle),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers",
                get(sleepers::list_sleepers),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/authorize",
                post(sleepers::authorize_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/revoke",
                post(sleepers::revoke_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/renew",
                post(sleepers::renew_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/fire",
                post(sleepers::fire_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/disable",
                post(orders::disable_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/sleepers/{name}/enable",
                post(orders::enable_sleeper),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/withdraw",
                post(held::withdraw),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/verdict",
                post(verdicts::give),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/verify",
                post(verdicts::verify),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/probe",
                post(verdicts::probe),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/rename",
                post(rename_user_mission),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/actions/{control_id}",
                get(controls::control_status),
            )
            .route(
                "/v1/user/operations/{operation_id}/timeline",
                get(timeline::operation_timeline),
            )
            .route(
                "/v1/user/pools/{pool}/rename",
                post(account_names::rename_pool),
            )
            .route(
                "/v1/user/pools/{pool}/{account}/rename",
                post(account_names::rename_account),
            )
            .route("/v1/user/assistant/pools", get(pools::assistant_pools))
            .route(
                "/v1/user/assistant/pools/{pool}/{account}/clear-limit",
                post(pools::clear_assistant_limit),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools",
                get(pools::operation_pools),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools/{pool}/{account}/clear-limit",
                post(pools::clear_limit),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools/{pool}/{account}/usage",
                post(pools::read_usage),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools/{pool}/{account}/login",
                axum::routing::delete(pools::forget_login),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools/{pool}/{account}/login/stations",
                post(pools::add_login_station),
            )
            .route(
                "/v1/user/operations/{operation_id}/pools/{pool}/{account}/login/stations/{station}",
                axum::routing::delete(pools::remove_login_station),
            )
            .route("/v1/user/access", get(access_admin::read_global_policy))
            .route("/v1/user/access/forms/{kind}", get(access_admin::global_form))
            .route(
                "/v1/user/access/roles/{role}",
                axum::routing::put(access_admin::put_role).delete(access_admin::delete_role),
            )
            .route(
                "/v1/user/access/rules",
                axum::routing::put(access_admin::put_rules),
            )
            .route(
                "/v1/user/access/delegable",
                axum::routing::put(access_admin::put_delegable),
            )
            .route(
                "/v1/user/access/chief",
                axum::routing::put(access_admin::put_chief),
            )
            .route("/v1/user/access/check", get(access_admin::check))
            .route(
                "/v1/user/access/sign-in",
                get(sign_in::read_policy)
                    .put(sign_in::put_policy)
                    .delete(sign_in::remove_policy),
            )
            .route(
                "/v1/user/operations/{operation_id}/access",
                get(access_admin::read_operation_policy),
            )
            .route(
                "/v1/user/operations/{operation_id}/access/forms/{kind}",
                get(access_admin::operation_form),
            )
            .route(
                "/v1/user/operations/{operation_id}/access/roles/{role}",
                axum::routing::put(access_admin::put_operation_role)
                    .delete(access_admin::delete_operation_role),
            )
            .route(
                "/v1/user/operations/{operation_id}/access/rules",
                axum::routing::put(access_admin::put_operation_rules),
            )
            .route("/v1/user/compartments", get(compartments::list))
            .route("/v1/user/compartment-form", get(compartments::form))
            .route(
                "/v1/user/compartments/{id}",
                get(compartments::show)
                    .put(compartments::put)
                    .delete(compartments::remove),
            )
            .route(
                "/v1/user/compartments/{id}/covers/{resource}",
                axum::routing::put(compartments::put_cover).delete(compartments::remove_cover),
            )
            .route(
                "/v1/user/compartments/{id}/read-in/{subject}",
                axum::routing::put(compartments::put_read_in)
                    .delete(compartments::remove_read_in),
            )
            .route("/v1/user/keys", get(keys::list).post(keys::create))
            .route("/v1/user/keys/{id}", axum::routing::delete(keys::revoke))
            .route("/v1/user/accounts", get(accounts::list))
            .route("/v1/user/account-forms/{kind}", get(accounts::form))
            .route("/v1/user/models", get(models::list))
            .route(
                "/v1/user/accounts/{name}",
                axum::routing::put(accounts::put_account).delete(departed::remove_account),
            )
            .route(
                "/v1/user/accounts/{name}/secret",
                post(accounts::reset_secret),
            )
            .route(
                "/v1/user/accounts/{name}/unlock",
                post(accounts::unlock),
            )
            .route(
                "/v1/user/accounts/{name}/pins",
                get(account_pins::pins_of).post(account_pins::change_pins),
            )
            .route("/v1/user/providers", get(providers::all))
            .route("/v1/user/gateways", get(relay::list))
            .route(
                "/v1/user/stations/{station_id}/providers",
                get(providers::of_host),
            )
            .route(
                "/v1/user/stations/{station_id}/libraries",
                get(libraries::of_host),
            )
            .route(
                "/v1/user/stations/{station_id}/libraries/approve",
                post(libraries::approve),
            )
            .route("/v1/user/schemas", get(vocabularies::list))
            .route("/v1/user/schemas/{name}", get(vocabularies::show))
            .route("/v1/user/view-catalog", get(vocabularies::view_catalog))
            .route("/v1/user/resources", get(roster::resources))
            .route("/v1/user/policies/effective", get(policy::effective_view))
            .route("/v1/user/resources/apply", post(roster::apply))
            .route(
                "/v1/user/resources/{kind}/{key}/history",
                get(roster::history),
            )
            .route("/v1/user/roster/{kind}", get(roster::records))
            .route(
                "/v1/user/roster/operation/{id}/effective",
                get(roster::effective),
            )
            .route(
                "/v1/user/roster/{kind}/schema",
                get(roster::form)
                    .put(roster::put_record_keyed_schema)
                    .delete(roster::remove_record_keyed_schema),
            )
            .route(
                "/v1/user/roster/{kind}/{key}",
                axum::routing::put(roster::put_record).delete(roster::remove_record),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink",
                get(green_ink::pending),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/expired",
                get(green_ink::expired),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/rejected",
                get(green_ink::rejected),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/sources",
                get(green_ink::sources),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/questions",
                get(green_ink::questions),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/rearm",
                post(green_ink::rearm),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/approve",
                post(green_ink::approve),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/answer",
                post(green_ink::answer),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/reject",
                post(green_ink::reject),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/rework",
                post(green_ink::rework),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/say",
                post(green_ink::say),
            )
            .route(
                "/v1/user/operations/{operation_id}/green-ink/{request_id}/revoke",
                post(green_ink::revoke),
            )
            .route(
                "/v1/user/operations/{operation_id}/class-authorizations",
                get(green_ink::list_classes).post(green_ink::create_class),
            )
            .route(
                "/v1/user/operations/{operation_id}/class-authorizations/{id}",
                axum::routing::delete(green_ink::revoke_class),
            )
            .route("/v1/user/attach-grants", post(issue_user_attach_token))
            .route("/v1/user/moneypenny", get(moneypenny::socket))
            .route("/v1/auth/link-keys", post(browser_link::pair))
            .route("/v1/socket/browser/link", get(browser_link::socket))
            .route("/v1/station/link", post(station_link::enrol))
            .route("/v1/links", get(station_link::document))
            .route("/v1/links/station", get(station_link::socket))
            .route("/v1/links/node", get(node_link::socket))
            .route("/v1/links/node/offer", get(node_link::offer))
            .route(
                "/v1/user/stations/{station_id}",
                axum::routing::delete(station_forget::forget),
            )
            .route(
                "/v1/user/stations/{station_id}/stopped",
                axum::routing::put(station_stop::stop).delete(station_stop::resume),
            )
            .route(
                "/v1/user/stations/{station_id}/link",
                axum::routing::delete(station_link::unlink),
            )
            .route(
                "/v1/user/stations/{station_id}/certificate",
                post(station_link::renew_certificate),
            )
            .route(
                "/v1/user/stations/{station_id}/host/grants",
                get(node_grants::list).post(node_grants::create),
            )
            .route(
                "/v1/user/stations/{station_id}/host/grants/{grant}",
                axum::routing::delete(node_grants::revoke),
            )
            .route(
                "/v1/user/stations/{station_id}/host/status",
                post(node_repair::status),
            )
            .route(
                "/v1/user/stations/{station_id}/host/logs",
                post(node_repair::logs),
            )
            .route(
                "/v1/user/stations/{station_id}/host/repair",
                post(node_repair::repair),
            )
            .route(
                "/v1/user/stations/{station_id}/host/requests",
                get(node_repair::requests),
            )
            .route(
                "/v1/user/stations/{station_id}/host/requests/{request}/decide",
                post(node_repair::decide),
            )
            .route(
                "/v1/user/me/bohio-keys",
                get(node_grants::keys).post(node_grants::enrol),
            )
            .route(
                "/v1/user/me/bohio-keys/{key}",
                axum::routing::delete(node_grants::forget),
            )
            .route("/v1/user/moneypenny/commands", get(moneypenny::commands::list))
            .route(
                "/v1/user/assistant/agent-links",
                post(moneypenny::links::create).get(moneypenny::links::list),
            )
            .route(
                "/v1/user/assistant/agent-links/{id}",
                axum::routing::delete(moneypenny::links::revoke),
            )
            .route(
                "/v1/user/assistant/agent-links/{id}/confirm",
                post(moneypenny::links::confirm),
            )
            .route("/v1/assistant/agent-link", get(moneypenny::links::socket))
            .route(
                "/v1/user/assistant/mcp-tokens",
                post(moneypenny::mcp_tokens::mint),
            )
            .route(
                "/v1/user/assistant/mcp-tokens/{id}",
                axum::routing::delete(moneypenny::mcp_tokens::revoke),
            )
            .route(
                "/v1/user/assistant/proposals",
                get(moneypenny::proposals::list),
            )
            .route(
                "/v1/user/assistant/proposals/{id}",
                axum::routing::delete(moneypenny::proposals::cancel),
            )
            .route(
                "/v1/user/assistant/proposals/{id}/confirm",
                post(moneypenny::proposals::confirm),
            )
            .route(
                "/v1/user/moneypenny/images/{sha256}",
                get(moneypenny::user_image),
            )
            .route(
                "/v1/station/assistant/images/{sha256}",
                get(moneypenny::station_image),
            )
            .route("/v1/moneypenny/mcp", post(moneypenny::mcp::endpoint))
            .route("/v1/mcp", post(moneypenny::mcp::external::endpoint))
            .route("/v1/user/charges", get(charges::list))
            .route("/v1/user/charges/{scope}", get(charges::show))
            .route("/v1/user/charges/{scope}/document", get(charges::document))
            .route(
                "/v1/user/charges/{scope}/acknowledge",
                post(charges::acknowledge),
            )
            .route("/v1/user/charges/{scope}/wake", post(charges::wake))
            .route("/v1/user/charges/{scope}/messages", post(charges::send))
            .route(
                "/v1/user/charges/{scope}/conversation",
                get(charges::conversation),
            )
            .route("/v1/user/charges/{scope}/restart", post(charges::restart))
            .route("/v1/socket/attach", get(run_attach::socket))
            .route("/v1/socket/sign-in", get(account_sign_in::socket))
            .route("/v1/user/sign-in/services", get(account_sign_in::services))
            .route("/v1/station/hub/next", get(run_attach::next))
            .route("/v1/station/hub/frames", post(run_attach::frames))
            .route("/v1/station/assistant/next", get(moneypenny::next))
            .route("/v1/station/assistant/reports", post(moneypenny::reports))
            .route(
                "/v1/station/assistant/cables",
                get(moneypenny::cable_standing),
            )
            .route("/v1/auth/methods", get(auth_methods))
            .route("/v1/auth/login", post(login))
            .route("/v1/auth/negotiate", post(negotiate::negotiate))
            .route(
                "/v1/auth/passkey/challenge",
                post(second_factor::passkey::challenge),
            )
            .route("/v1/user/passkeys", get(second_factor::passkey::list))
            .route(
                "/v1/user/passkeys/begin",
                post(second_factor::passkey::begin),
            )
            .route(
                "/v1/user/passkeys/finish",
                post(second_factor::passkey::finish),
            )
            .route(
                "/v1/user/passkeys/{id}",
                axum::routing::patch(second_factor::passkey::relabel)
                    .delete(second_factor::passkey::remove),
            )
            .route("/v1/auth/enrol", post(second_factor::begin_first))
            .route("/v1/auth/enrol/confirm", post(second_factor::confirm_first))
            .route("/v1/user/factors", get(second_factor::state))
            .route(
                "/v1/user/factors/totp",
                post(second_factor::begin_enrolment),
            )
            .route(
                "/v1/user/factors/totp/confirm",
                post(second_factor::confirm_enrolment),
            )
            .route(
                "/v1/user/access/factors/{person}",
                axum::routing::delete(second_factor::reset),
            )
            .route("/v1/auth/logout", post(logout))
            .route("/v1/auth/renew", post(renew))
            .route("/v1/auth/resume", post(resume))
            .route("/v1/auth/session", get(access_session))
            .route("/v1/user/attention", get(attention::read))
            .route("/v1/user/brief", get(brief::read))
            .route("/v1/user/tasks", get(tasks::read))
            .route("/v1/user/reports/unassessed", get(reports::unassessed))
            .route("/v1/user/profile", get(user_profile))
            .route(
                "/v1/user/oo-preferences",
                get(oo_preferences::read).put(oo_preferences::write),
            )
            .route("/v1/user/audit", get(user_audit))
            .route(
                "/v1/user/principals",
                get(principals::search).post(principals::lookup),
            )
            .route("/v1/user/principals/{subject}", get(principals::person))
            .route(
                "/v1/user/operations/{operation_id}/runs/{run_id}/context",
                get(transcripts::mission_context),
            )
            .route(
                "/v1/user/operations/{operation_id}/missions/{mission_id}/ledger",
                get(transcripts::mission_ledger),
            )
            .route(
                "/v1/user/assistant/conversations",
                get(transcripts::conversations),
            )
            .route(
                "/v1/user/assistant/conversations/{id}/log",
                get(transcripts::conversation_log),
            )
            .route(
                "/v1/user/assistant/conversations/{id}/context",
                get(transcripts::conversation_context),
            )
            .route(
                "/v1/user/assistant/conversations/{id}/transcript",
                get(transcripts::conversation_transcript),
            )
            .route("/v1/user/mcp/{name}/tools", post(mcp_tools::tools))
            .route("/v1/user/overlays", get(mcp_tools::overlays))
            .route("/v1/loadouts", get(loadouts::list))
            .route(
                "/v1/user/operations/{operation_id}/loadouts",
                get(loadouts::open),
            )
            .route("/v1/loadouts/preview", post(loadouts::preview))
            .route(
                "/v1/user/stations/pairing",
                get(stations_pairing::status),
            )
            .route(
                "/v1/user/stations/pairing/invite",
                post(stations_pairing::invite),
            )
            .route(
                "/v1/user/stations/pairing/pin",
                post(stations_pairing::show_pin).delete(stations_pairing::clear_pin),
            )
            .route(
                "/v1/user/stations/pairing/submit",
                post(stations_pairing::submit),
            )
            .route(
                "/v1/user/stations/pairing/devices/inspect",
                post(stations_pairing::device),
            )
            .route(
                "/v1/user/stations/pairing/devices/approve",
                post(stations_pairing::approve),
            )
            .route(
                "/v1/user/stations/pairing/devices/deny",
                post(stations_pairing::deny),
            )
            .route("/v1/station/mcp-tools/next", get(mcp_tools::next))
            .route(
                "/v1/station/mcp-tools/{id}/result",
                post(mcp_tools::result),
            )
            .route("/v1/station/credential", get(station_auth::credential))
            .route("/v1/station/pairing/next", get(stations_pairing::next))
            .route("/v1/station/host/next", get(node_repair::next))
            .route("/v1/station/host/{id}/result", post(node_repair::result))
            .route(
                "/v1/station/pairing/{id}/result",
                post(stations_pairing::result),
            )
            .route("/v1/station/source-reads/next", get(source_reads::next))
            .route(
                "/v1/station/source-reads/{id}/result",
                post(source_reads::result),
            )
            .route("/v1/station/runs", post(register_run))
            .route(
                "/v1/station/runs/{run_id}/lifecycle/{sequence}",
                post(publish_lifecycle),
            )
            .route(
                "/v1/station/runs/{run_id}/terminal/{sequence}",
                post(publish_terminal_output),
            )
            .route(
                "/v1/station/runs/{run_id}/size/{columns}/{rows}",
                post(publish_terminal_size),
            )
            .route(
                "/v1/station/runs/{run_id}/events/{sequence}",
                post(ingest_event),
            )
            .route("/v1/station/attach-grants", post(issue_attach_token))
            .route("/v1/station/access-tokens", post(issue_access_token))
            .route(
                "/v1/station/first-start-access-tokens",
                post(issue_first_start_access_token),
            )
            .route(
                "/v1/station/access-tokens/{token_id}",
                axum::routing::delete(revoke_access_token),
            )
            .route("/v1/station/inputs/next", get(next_agent_input))
            .route(
                "/v1/station/controls/next",
                get(controls::next_station_control),
            )
            .route(
                "/v1/station/controls/{control_id}/result",
                post(controls::report_station_control),
            )
            .route("/v1/attach", post(exchange_attach_token))
            .route("/v1/socket/{run_id}", get(websocket_attach))
            .merge(liaison::routes())
            .merge(secret_routes())
            .layer(axum::extract::DefaultBodyLimit::max(max_frame_bytes))
            .merge(base)
            .with_state(self.clone())
            .layer(axum::middleware::from_fn(crate::finish_writes::finish_writes))
            .layer(axum::middleware::from_fn_with_state(
                self.clone(),
                station_auth::station_guard,
            ));
        match pages {
            Some(pages) => router.merge(pages.with_state(self)),
            None => router,
        }
    }
}
