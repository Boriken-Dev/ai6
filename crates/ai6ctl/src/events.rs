//! `ai6ctl events`: an Operation's activity timeline, or the part of it that concerns one
//! Station, Sleeper, charge, Mission or Run, read through the gateway by cursor.
//!
//! The gateway filters by the caller's permissions (`audit.read` on the Operation) and marks a
//! page it could not read in full (`gaps`); this prints that mark, and passes every text it shows
//! through the credential mask. With `-o json` it prints the gateway's page, masked, one per line.
//! Following goes on from its cursor while the gateway is away, as over a restart of it.

use std::collections::BTreeMap;
use std::time::Duration;

use ai6::directorates::q::outbound::{SecretSet, mask};
use clap::{Args, ValueEnum};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};

use crate::access::{Failed, read_typed, url};
use crate::plain;

/// How a read is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum Format {
    /// One tab-separated line per item.
    Text,
    /// The gateway's page, one per line.
    Json,
}

/// One timeline item as the gateway serves it (`universal_exports::timeline::TimelineItem`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Item {
    pub(crate) id: String,
    pub(crate) at: f64,
    pub(crate) kind: String,
    pub(crate) action: String,
    pub(crate) operation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) station_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mission_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) handle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) target: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) detail: BTreeMap<String, String>,
}

/// A source of the timeline that was not read in full.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Gap {
    pub(crate) source: String,
    /// `unavailable` or `cut`.
    pub(crate) status: String,
}

/// One page, as `universal_exports::timeline::TimelinePage` serves it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Page {
    pub(crate) operation_id: String,
    pub(crate) items: Vec<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) next_cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) gaps: Vec<Gap>,
}

#[derive(Debug, Args)]
pub(crate) struct EventsArgs {
    /// The Operation whose timeline is read (needs audit.read on it).
    #[arg(long)]
    operation: String,
    /// Only what concerns this Mission.
    #[arg(long, group = "scope")]
    mission: Option<String>,
    /// Only what concerns this Station.
    #[arg(long, group = "scope")]
    station: Option<String>,
    /// Only the events of this Sleeper.
    #[arg(long, group = "scope")]
    sleeper: Option<String>,
    /// Only the events of this charge: `m`, `operation:CODENAME` or `station:ID`.
    #[arg(long, group = "scope")]
    charge: Option<String>,
    /// Only what concerns this Run.
    #[arg(long, group = "scope")]
    run: Option<String>,
    /// Read forward from here, oldest first: Unix seconds, or how long ago (`90s`, `15m`, `2h`,
    /// `3d`). Without it the newest page is read.
    #[arg(long)]
    since: Option<String>,
    /// Go on reading as items arrive, from `--since` or from now, until interrupted. While the
    /// gateway is away it is asked again, and the reading goes on from where it stood.
    #[arg(long)]
    follow: bool,
    /// Seconds between reads while following and nothing new has come.
    #[arg(long, default_value_t = 5)]
    interval: u64,
    /// Items in a page (the gateway's own bound applies).
    #[arg(long)]
    limit: Option<usize>,
    /// The `next_cursor` of an earlier read: the page of items older than it.
    #[arg(long, conflicts_with_all = ["since", "follow"])]
    cursor: Option<String>,
    /// How to print.
    #[arg(short = 'o', long, value_enum, default_value = "text")]
    output: Format,
}

/// Where a reader stands: the position of the newest item it was given.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Follower {
    after: Option<String>,
}

impl Follower {
    /// Takes in a forward page. A page that names a cursor moves the reader there; one that
    /// names none (nothing newer, from a read that began at a time) leaves it where it was.
    pub(crate) fn advance(&mut self, page: &Page) {
        if let Some(cursor) = &page.next_cursor {
            self.after = Some(cursor.clone());
        }
    }

    /// The query parameter that reads on from here, when it is anywhere yet.
    pub(crate) fn query(&self) -> Option<(&'static str, String)> {
        self.after.clone().map(|cursor| ("after", cursor))
    }
}

/// `text` as a time `now` (Unix seconds) back from a span, or Unix seconds.
///
/// # Errors
///
/// Says what `--since` takes when `text` is neither.
pub(crate) fn since_of(text: &str, now: f64) -> Result<f64, String> {
    let wrong = || format!("--since {text:?} is Unix seconds or a span such as 90s, 15m, 2h or 3d");
    let text = text.trim();
    if let Ok(at) = text.parse::<f64>() {
        return if at.is_finite() && at >= 0.0 {
            Ok(at)
        } else {
            Err(wrong())
        };
    }
    let (count, unit) = text.split_at(text.len().saturating_sub(1));
    let count: f64 = count.parse().map_err(|_| wrong())?;
    let seconds = match unit {
        "s" => 1.0,
        "m" => 60.0,
        "h" => 3_600.0,
        "d" => 86_400.0,
        _ => return Err(wrong()),
    };
    if !count.is_finite() || count < 0.0 {
        return Err(wrong());
    }
    Ok((now - count * seconds).max(0.0))
}

/// The query of a read: the scope, the bound and where it starts.
pub(crate) fn query_of(
    args: &EventsArgs,
    from: Option<(&'static str, String)>,
    since: Option<f64>,
) -> Vec<(&'static str, String)> {
    let mut pairs = Vec::new();
    for (name, value) in [
        ("mission", &args.mission),
        ("station", &args.station),
        ("sleeper", &args.sleeper),
        ("charge", &args.charge),
        ("run", &args.run),
        ("cursor", &args.cursor),
    ] {
        if let Some(value) = value {
            pairs.push((name, value.clone()));
        }
    }
    if let Some(limit) = args.limit {
        pairs.push(("limit", limit.to_string()));
    }
    match (from, since) {
        (Some(from), _) => pairs.push(from),
        (None, Some(since)) => pairs.push(("since", since.to_string())),
        (None, None) => {}
    }
    pairs
}

/// What marks a read that left something out, or `None` when it read everything.
pub(crate) fn partial_notice(gaps: &[Gap]) -> Option<String> {
    if gaps.is_empty() {
        return None;
    }
    let parts: Vec<String> = gaps
        .iter()
        .map(|gap| {
            let why = match gap.status.as_str() {
                "cut" => "older records were not read: the store holds more than the read takes",
                "unavailable" => "it could not be read",
                other => other,
            };
            format!("{}: {}", plain(&gap.source), plain(why))
        })
        .collect();
    Some(format!("PARTIAL READ\t{}", parts.join("; ")))
}

/// Text from a record as it is shown: a credential in it masked, control characters replaced.
pub(crate) fn shown(text: &str) -> String {
    plain(&mask(text, &SecretSet::default()))
}

/// Writes JSON with a credential in any text masked. A text comes here in pieces cut at what JSON
/// escapes, and no credential's shape holds such a character.
struct Masking;

impl serde_json::ser::Formatter for Masking {
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        writer.write_all(mask(fragment, &SecretSet::default()).as_bytes())
    }
}

/// `answer` as one line of JSON with a credential in any of its texts masked, for a reader that
/// takes it as data.
pub(crate) fn masked_json(answer: &impl Serialize) -> Result<String, String> {
    let mut line = Vec::new();
    answer
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut line, Masking,
        ))
        .map_err(|error| error.to_string())?;
    String::from_utf8(line).map_err(|error| error.to_string())
}

/// One item as a line: its time, what happened, where, to what, by whom, and its details.
pub(crate) fn item_line(item: &Item) -> String {
    let part = |value: &Option<String>| {
        value
            .as_deref()
            .map(shown)
            .unwrap_or_else(|| "-".to_owned())
    };
    let mission = match (&item.handle, &item.mission_id) {
        (Some(handle), _) => shown(handle),
        (None, mission) => part(mission),
    };
    let detail = item
        .detail
        .iter()
        .map(|(key, value)| format!("{}={}", shown(key), shown(value)))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "{}\t{}.{}\t{}\t{}\t{}\t{}\t{}\t{}",
        item.at as i64,
        shown(&item.kind),
        shown(&item.action),
        part(&item.station_id),
        mission,
        part(&item.run_id),
        part(&item.actor),
        part(&item.target),
        detail
    )
}

fn print_page(page: &Page, format: Format, oldest_first: bool) {
    match format {
        Format::Json => {
            if let Ok(text) = masked_json(page) {
                println!("{text}");
            }
        }
        Format::Text => {
            if let Some(notice) = partial_notice(&page.gaps) {
                eprintln!("{notice}");
            }
            let mut items: Vec<&Item> = page.items.iter().collect();
            if !oldest_first {
                items.reverse();
            }
            for item in items {
                println!("{}", item_line(item));
            }
        }
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

async fn read(
    client: &Client,
    server: &Url,
    token: &str,
    operation: &str,
    pairs: &[(&'static str, String)],
) -> Result<Page, Failed> {
    let mut address = url(server, &["operations", operation, "timeline"])
        .map_err(|why| Failed { away: false, why })?;
    address
        .query_pairs_mut()
        .extend_pairs(pairs.iter().map(|(k, v)| (*k, v.as_str())));
    read_typed(client, token, address).await
}

pub(crate) async fn run(
    client: &Client,
    server: &Url,
    token: &str,
    args: EventsArgs,
) -> Result<(), String> {
    let since = match (&args.since, args.follow) {
        (Some(text), _) => Some(since_of(text, now())?),
        (None, true) => Some(now()),
        (None, false) => None,
    };
    let forward = since.is_some();
    let mut follower = Follower::default();
    let pause = Duration::from_secs(args.interval.max(1));
    let mut away = false;
    // A bounded number of reads when not following: a forward read goes on until it is caught up.
    for _ in 0..if args.follow { usize::MAX } else { 1_000 } {
        let pairs = query_of(&args, follower.query(), since);
        let page = match read(client, server, token, &args.operation, &pairs).await {
            Ok(page) => page,
            Err(failed) if failed.away && args.follow => {
                if !away {
                    eprintln!("AWAY\t{}; asking again from the same place", failed.why);
                }
                away = true;
                tokio::time::sleep(pause).await;
                continue;
            }
            Err(failed) => return Err(failed.why),
        };
        if std::mem::take(&mut away) {
            eprintln!("BACK\tUniversal Exports answers again");
        }
        print_page(&page, args.output, forward);
        follower.advance(&page);
        if !forward {
            if let (Some(cursor), Format::Text) = (&page.next_cursor, args.output) {
                eprintln!("older\t--cursor {}", plain(cursor));
            }
            return Ok(());
        }
        if page.items.is_empty() {
            if !args.follow {
                return Ok(());
            }
            tokio::time::sleep(pause).await;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, at: f64) -> Item {
        Item {
            id: id.to_owned(),
            at,
            kind: "lifecycle".to_owned(),
            action: "working".to_owned(),
            operation_id: "G".to_owned(),
            station_id: None,
            mission_id: Some("m-1".to_owned()),
            handle: Some("G-1".to_owned()),
            run_id: None,
            actor: None,
            target: None,
            detail: BTreeMap::new(),
        }
    }

    fn page(items: Vec<Item>, next: Option<&str>) -> Page {
        Page {
            operation_id: "G".to_owned(),
            items,
            next_cursor: next.map(str::to_owned),
            gaps: Vec::new(),
        }
    }

    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: EventsArgs,
    }

    fn try_args(extra: &[&str]) -> Result<EventsArgs, clap::Error> {
        let mut all = vec!["events", "--operation", "G"];
        all.extend_from_slice(extra);
        <Cli as clap::Parser>::try_parse_from(all).map(|cli| cli.args)
    }

    fn args(extra: &[&str]) -> EventsArgs {
        try_args(extra).unwrap()
    }

    #[test]
    fn events_follow_goes_on_from_its_cursor() {
        let args = args(&["--follow", "--station", "worker"]);
        let mut follower = Follower::default();
        // Nothing yet: the read starts at its time, and carries the scope.
        let first = query_of(&args, follower.query(), Some(100.0));
        assert!(first.contains(&("since", "100".to_owned())), "{first:?}");
        assert!(
            first.contains(&("station", "worker".to_owned())),
            "{first:?}"
        );
        assert!(!first.iter().any(|(name, _)| *name == "after"));

        // A page that came moves the reader to its cursor, and the next read goes on from there
        // and no longer from the time.
        follower.advance(&page(vec![item("event:a", 101.0)], Some("c1")));
        let second = query_of(&args, follower.query(), Some(100.0));
        assert!(second.contains(&("after", "c1".to_owned())), "{second:?}");
        assert!(
            !second.iter().any(|(name, _)| *name == "since"),
            "{second:?}"
        );

        // A quiet read leaves it where it was; the next one still goes on from `c1`.
        follower.advance(&page(Vec::new(), None));
        assert_eq!(follower.query(), Some(("after", "c1".to_owned())));
        follower.advance(&page(vec![item("event:b", 102.0)], Some("c2")));
        assert_eq!(follower.query(), Some(("after", "c2".to_owned())));
    }

    #[test]
    fn a_partial_read_is_marked() {
        assert_eq!(partial_notice(&[]), None);
        let notice = partial_notice(&[
            Gap {
                source: "audit:operation:G".to_owned(),
                status: "cut".to_owned(),
            },
            Gap {
                source: "events".to_owned(),
                status: "unavailable".to_owned(),
            },
        ])
        .expect("a read with gaps is marked");
        assert!(notice.starts_with("PARTIAL READ"), "{notice}");
        assert!(notice.contains("audit:operation:G"), "{notice}");
        assert!(notice.contains("events: it could not be read"), "{notice}");

        // The page keeps its gaps when printed as the gateway served it.
        let mut served = page(vec![item("event:a", 1.0)], None);
        served.gaps.push(Gap {
            source: "events".to_owned(),
            status: "unavailable".to_owned(),
        });
        let text = serde_json::to_string(&served).unwrap();
        assert!(text.contains("\"gaps\""), "{text}");
        let back: Page = serde_json::from_str(&text).unwrap();
        assert_eq!(back, served);
    }

    #[test]
    fn what_an_event_shows_has_its_credentials_masked() {
        let mut leaking = item("event:a", 5.0);
        leaking.actor = Some("ghp_abcdefghijklmnopqrstuvwxyz0123456789".to_owned());
        leaking.detail.insert(
            "reason".to_owned(),
            "pushed with ghp_abcdefghijklmnopqrstuvwxyz0123456789 and\u{7}bell".to_owned(),
        );
        // At the start of a line, where JSON writes the letter `n` before it.
        leaking.detail.insert(
            "log".to_owned(),
            "\nglpat-abcdefghijklmnopqrstuvwxyz".to_owned(),
        );
        let line = item_line(&leaking);
        assert!(!line.contains("ghp_abcdef"), "{line}");
        assert!(
            !line.contains("abcdefghijklmnopqrstuvwxyz0123456789"),
            "{line}"
        );
        assert!(line.contains("pushed with"), "{line}");
        assert!(!line.contains('\u{7}'), "{line}");
        assert!(line.contains("lifecycle.working"), "{line}");
        assert!(line.contains("G-1"), "{line}");

        // As data it is masked too, and still the gateway's page.
        let text = masked_json(&page(vec![leaking.clone()], Some("c1"))).unwrap();
        assert!(!text.contains("ghp_abcdef"), "{text}");
        assert!(!text.contains("glpat-abc"), "{text}");
        let shown: Page = serde_json::from_str(&text).unwrap();
        assert_eq!(shown.items[0].id, leaking.id);
        assert_eq!(shown.next_cursor.as_deref(), Some("c1"));
    }

    #[test]
    fn since_takes_seconds_or_a_span() {
        assert_eq!(since_of("1700000000", 5.0), Ok(1_700_000_000.0));
        assert_eq!(since_of("15m", 10_000.0), Ok(9_100.0));
        assert_eq!(since_of("2h", 10_000.0), Ok(2_800.0));
        assert_eq!(since_of("3d", 100.0), Ok(0.0));
        for wrong in ["", "x", "-5", "5w", "m", "nan"] {
            assert!(since_of(wrong, 1.0).is_err(), "{wrong}");
        }
    }

    #[test]
    fn one_scope_at_a_time() {
        assert!(try_args(&["--station", "a", "--run", "b"]).is_err());
        assert!(try_args(&["--station", "a"]).is_ok());
        assert!(try_args(&["--cursor", "c", "--follow"]).is_err());
    }
}
