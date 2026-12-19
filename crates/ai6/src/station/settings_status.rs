//! Presentation of settings and runtime fallbacks at the application boundary.
//!
//! A producer states a [`SettingsNotice`] (its class, setting, value and default) and the sentence
//! is made from those fields once, by [`SettingsNotice::line`]. Nothing here reads a sentence.

pub use ai6_diptel::station::{NoticeKind, SettingsClass, SettingsNotice};

/// A rule of `allowed_tools` that a handler's default list does not hold: it adds the rule to what
/// the Agent's `who` Runs (`desk` or `field`) may call, and `note` says what else it does.
#[must_use]
pub fn allowed_tool(rule: &str, who: &str, note: Option<&str>) -> SettingsNotice {
    let detail = match note {
        Some(note) => format!("adds it to what its {who} Runs may call: {note}"),
        None => format!("adds it to what its {who} Runs may call"),
    };
    SettingsNotice::non_default("allowed_tools", rule, "[]").detail(detail)
}

/// The sentences of `notices`, each made from its fields.
#[must_use]
pub fn lines(notices: &[SettingsNotice]) -> Vec<String> {
    notices.iter().map(SettingsNotice::line).collect()
}

/// Formats a line for the process's standard error.
#[must_use]
pub fn log_line(program: &str, notice: &SettingsNotice) -> String {
    let level = if notice.class == SettingsClass::Fallback {
        "warning"
    } else {
        "info"
    };
    format!("{program}: {level}: {}", notice.line())
}

/// Writes a classified report as a `tracing` event: a fallback is a warning, a configured choice
/// and a risk status are `info` events, the class in the `status` field. The application owns the
/// subscriber that decides what an operator sees.
pub fn log(program: &str, notice: SettingsNotice) {
    let line = notice.line();
    match notice.class {
        SettingsClass::Fallback => {
            tracing::warn!(program, status = "fallback", "{line}");
        }
        SettingsClass::RiskStatus => {
            tracing::info!(program, status = "risk_status", "{line}");
        }
        SettingsClass::Configured => {
            tracing::info!(program, status = "configured", "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_class_comes_from_the_producer_not_its_words() {
        // The same words under two producers keep the class each producer gave.
        let risk = SettingsNotice::risk(NoticeKind::PluginUnpinned, "library a.so")
            .detail("could not be pinned");
        let fallback = SettingsNotice::fallback(NoticeKind::Unavailable, "library a.so")
            .detail("loads because the plugin profile is report");
        assert_eq!(risk.class, SettingsClass::RiskStatus);
        assert_eq!(fallback.class, SettingsClass::Fallback);
        assert_eq!(risk.path, "library a.so");
        let configured = SettingsNotice::non_default("unex.access_cache_ttl", "90s", "60s");
        assert_eq!(configured.class, SettingsClass::Configured);
        assert_eq!(configured.kind, NoticeKind::NonDefault);
        assert_eq!(
            configured.line(),
            "unex.access_cache_ttl = 90s (default: 60s)"
        );
    }

    #[test]
    fn the_line_is_made_from_the_fields() {
        let notice = SettingsNotice::fallback(NoticeKind::Unavailable, "relay_key")
            .detail("not checked yet")
            .in_scope("Run \"a\"");
        assert_eq!(
            log_line("ai6", &notice),
            "ai6: warning: Run \"a\": relay_key: not checked yet"
        );
    }

    #[test]
    fn a_kind_a_newer_sender_names_reads_as_other() {
        let kind: NoticeKind = serde_json::from_str("\"newer_kind\"").unwrap();
        assert_eq!(kind, NoticeKind::Other("newer_kind".to_owned()));
        assert_eq!(
            serde_json::from_str::<NoticeKind>("\"not_applied\"").unwrap(),
            NoticeKind::NotApplied
        );
        assert_eq!(serde_json::to_string(&kind).unwrap(), "\"newer_kind\"");
    }
}
