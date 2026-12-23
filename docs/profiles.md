# Stricter profiles

AI6 starts working with nothing configured and asks a person for as little as it can: its
[charges](charges.md) check a Mission's report, decide the green ink steps that wait, settle held
briefs and lift a quarantine on their own. A person who wants to be asked chooses a stricter
profile. A profile is a [policy](configuration.md#policies-the-policies-record): named rules over
settings, each saying what a value may be and whether one outside it is reported or refused. Three
ship with AI6.

| Profile | What it is |
| --- | --- |
| `default` | The one in force when nothing is chosen. It reports most departures and refuses some: `crates/ai6/policies/default.toml` lists each rule with its note. |
| `attended` | `default` plus the choices for a person who wants to be asked. |
| `open` | No rules: every setting is accepted as it is. The limits of the install and of the system file still apply. |

## What `attended` changes

`attended` is `default` with these rules added. Each is a rule at a section and key of
`crates/ai6/policies/attended.toml`, the file that ships it.

| What | Under `default` | Under `attended` | Rule |
| --- | --- | --- | --- |
| Moneypenny beside Missions that run on her own host | Reported at every start with its reason: those Missions' Agents run as the same operating-system user and can read her tokens and act as the person she serves | Refused, and the start says so | `facts` `assistant.beside_local_missions` |
| Checking a Mission's report | The Station probes the deliverables when the Mission enters `verifying`, derives deliverables, reads the report's claims against the evidence, and has M verify what no Operation charge covers | None of it: the checking is left to a person who asks for it | `facts` `charge.verifies` |
| A green ink step that waits | An Operation's charge decides every built-in kind of step but `clearance`, without a person | Every request waits for a person | `operation` `green_ink.charge_decides` |
| A green ink request that expires undecided | Asked again before it parks | Parked, for a person to re-arm | `operation` `green_ink.re_asks_on_expiry` |
| A brief held as a duplicate, for the rate or for work its tracker proves landed | The Operation's charge settles it | A person decides every one | `operation` `vetting.charge_settles_held` |
| Class authorisations for proposals and issue creation | Shipped for each Operation | None shipped: a person promotes each | `operation` `vetting.shipped_class_days` |
| A quarantine | Lifts by itself when its window passes with no new incident | An operator, or M, releases it | `operation` `quarantine.lifts_itself` |

The tests that hold this: a quarantine lifts under `default` and `open` and not under `attended`
(`a_quarantine_lifts_by_itself_after_its_window_but_not_under_the_attended_profile`); Moneypenny is
reported under `default` and refused under `attended` (`facts_tests.rs`, beside_local_missions);
none of the verification choices is accepted under `attended`
(`PolicyLayers::accepts_verification`).

## Choosing one

The profile in force is the `use` key of the `policies` record, `default` when it is left out. The
record is global, edited like the other families by a person who holds `config.manage` on
`config:policies`:

```toml
use = "attended"
```

A policy of your own starts `from` a shipped one and lays its rules over it, so a stricter choice
for one Operation or one Station is a rule of yours, not a change to AI6
([the policies record](configuration.md#policies-the-policies-record) has the keys, the layers
and the system file that can fix a rule for every record).

`ai6 config check` tells what a choice does to the records already stored: a line for each setting
outside the policy (`report outside policy "attended": ...`, or `refuse refused by policy
"attended" ...`), and a count at the end. It exits 1 when one is refused and prints
`every record reads and the policy refuses nothing` when none is. The same findings reach the
Station's check-in.

## Not covered here

The page gives what the rules say and which tests hold them; no test follows a Mission end to end
under `attended`, so how a request that waits for a person looks in Outer Office is described
where each feature is: [verification](missions.md#verifying), [green ink](missions.md#green-ink), [held briefs](missions.md), [Medical](medical.md#quarantine) and
[Charges](charges.md).
