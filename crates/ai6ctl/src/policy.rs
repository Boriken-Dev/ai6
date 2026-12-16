//! `ai6ctl config policy show|derive|effective`: the policies the application is judged
//! against, through the gateway. A policy is named data: the shipped `default` and `open`, and
//! the ones the stored `policies` record holds.

use ai6::directorates::m::policies::{Install, PoliciesRecord, PolicyRecord};
use ai6::guatiao::ToValue as _;
use ai6::guatiao_serde::SerdeValue;
use clap::Subcommand;
use reqwest::Method;

use crate::plain;
use crate::resources::{Gateway, Output, document};

/// What `ai6ctl config policy` does.
#[derive(Debug, Subcommand)]
pub(crate) enum PolicyCommand {
    /// Print a policy, shipped or recorded, as the `policies` record would hold it.
    Show {
        /// The policy's name (`default`, `open`, or one the record holds).
        name: String,
        /// How to write it.
        #[arg(short = 'o', long, value_enum, default_value = "cfg")]
        output: Output,
    },
    /// Write a skeleton of a new policy into the `policies` record: it derives from another and
    /// holds no rules of its own yet.
    Derive {
        /// The new policy's name.
        name: String,
        /// The policy it derives from.
        #[arg(long, value_name = "POLICY", default_value = "default")]
        from: String,
        /// Store the record without asking when it has a finding the stored one does not.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Print the rules of the policy in force with the layer each came from.
    Effective,
}

/// The stored `policies` record, its key and revision (`"0"`: none stored).
async fn recorded(gateway: &Gateway<'_>) -> Result<(String, String, PoliciesRecord), String> {
    match gateway.list("policies", None).await?.into_iter().next() {
        Some(stored) => {
            let record = stored
                .definition
                .read::<PoliciesRecord>()
                .map_err(|error| format!("the stored policies record does not read: {error}"))?;
            Ok((stored.key, stored.revision, record))
        }
        None => Ok((
            "settings".to_owned(),
            "0".to_owned(),
            PoliciesRecord::default(),
        )),
    }
}

/// The policy `name`: the recorded one, which replaces a shipped one of its name, else the shipped one.
fn named(record: &PoliciesRecord, name: &str) -> Result<PolicyRecord, String> {
    if let Some(policy) = record.policy.get(name) {
        return Ok(policy.clone());
    }
    Install::shipped()
        .map_err(|error| error.to_string())?
        .policy(name)
        .cloned()
        .ok_or_else(|| format!("no policy named {}", plain(name)))
}

pub(crate) async fn run(gateway: &Gateway<'_>, command: PolicyCommand) -> Result<(), String> {
    match command {
        PolicyCommand::Show { name, output } => {
            let (key, _, record) = recorded(gateway).await?;
            let mut shown = PoliciesRecord::default();
            shown.policy.insert(name.clone(), named(&record, &name)?);
            let value = shown.to_value().map_err(|error| error.to_string())?;
            print!(
                "{}",
                document("policies", [(key, SerdeValue::new(value))], output.format())?
            );
            Ok(())
        }
        PolicyCommand::Derive { name, from, yes } => {
            let (key, revision, mut record) = recorded(gateway).await?;
            if record.policy.contains_key(&name) {
                return Err(format!(
                    "the policy {} is already in the record: change it with `ai6ctl edit policies`",
                    plain(&name)
                ));
            }
            named(&record, &from)?;
            let mut derived = PolicyRecord::default();
            derived.base = Some(from.clone());
            derived.description = Some(format!("Derived from {from}"));
            record.policy.insert(name, derived);
            let value = record.to_value().map_err(|error| error.to_string())?;
            gateway
                .put(
                    ("policies", &key),
                    None,
                    &revision,
                    SerdeValue::new(value),
                    yes,
                )
                .await
        }
        PolicyCommand::Effective => {
            let view: ai6::wire::policies::EffectivePolicyView = gateway
                .send(
                    Method::GET,
                    &["policies", "effective"],
                    &[],
                    None,
                    None::<&()>,
                )
                .await?;
            println!("policy\t{}", plain(&view.policy));
            for section in &view.sections {
                println!("[{}]", plain(&section.section));
                for line in &section.rules {
                    let expected = match (&line.rule.value, line.rule.values.is_empty()) {
                        (Some(value), _) => format!("{} {value}", line.rule.expect),
                        (None, false) => {
                            format!("{} {}", line.rule.expect, line.rule.values.join(", "))
                        }
                        (None, true) => line.rule.expect.clone(),
                    };
                    println!(
                        "{}\t{}\t{}\t{}\t{}",
                        plain(&line.key),
                        plain(&expected),
                        plain(&line.response),
                        plain(&line.layer),
                        plain(line.note.as_deref().unwrap_or(""))
                    );
                }
            }
            Ok(())
        }
    }
}

/// Prints each finding on a line of its own: what it asks for (`report` or `refuse`) and the
/// sentence naming the policy, the setting, its value and the rule.
pub(crate) fn print_findings(findings: &[ai6::wire::SettingFinding], indent: &str) {
    for finding in findings {
        println!(
            "{indent}finding\t{}\t{}",
            plain(&finding.response),
            plain(&finding.line())
        );
    }
}
