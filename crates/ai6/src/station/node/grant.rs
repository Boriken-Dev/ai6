//! What a grant is made of: Bohío's permission names as AI6 stores them, and the one grant a peer
//! holds when several apply.

use std::collections::BTreeSet;

use bohio::policy::{Grant, Permission};

/// Bohío's permission named `name`.
///
/// # Errors
///
/// `name` is not a permission of this Bohío revision: a name that has no meaning is refused where
/// it is written, never granted as something else.
pub fn permission(name: &str) -> Result<Permission, String> {
    Permission::from_name(name).ok_or_else(|| format!("{name:?} is not a Bohío permission"))
}

/// The Bohío names, in Bohío's order, every permission a Station can grant.
#[must_use]
pub fn permission_names() -> Vec<&'static str> {
    Permission::ALL
        .iter()
        .map(|permission| permission.name())
        .collect()
}

/// The grant `allow`, `fs_roots`, `programs` and forward rules say. Empty `programs` lets `exec` and
/// `shell` run any program, as Bohío's grants do; no `forward_connect` or `forward_listen` rule lets
/// the matching permission reach or bind nothing.
///
/// # Errors
///
/// An unknown permission name.
pub fn build(
    allow: &[String],
    fs_roots: &[String],
    programs: &[String],
    forward_connect: &[String],
    forward_listen: &[String],
) -> Result<Grant, String> {
    let allowed = allow
        .iter()
        .map(|name| permission(name))
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(Grant::allowing(allowed)
        .with_fs_roots(fs_roots.iter().map(String::as_str))
        .with_programs(programs.iter().map(String::as_str))
        .with_connect(forward_connect.iter().map(String::as_str))
        .with_listen(forward_listen.iter().map(String::as_str)))
}

/// Whether `grant` runs programs, whichever it names.
fn runs_programs(grant: &Grant) -> bool {
    grant.allows(Permission::Exec) || grant.allows(Permission::Shell)
}

/// A length of time as a person writes it: seconds, or a number and `s`, `m`, `h` or `d`.
///
/// # Errors
///
/// `text` is not a positive length of time.
pub fn parse_span(text: &str) -> Result<std::time::Duration, String> {
    let text = text.trim();
    let (digits, unit) = match text.char_indices().last() {
        Some((at, 's' | 'm' | 'h' | 'd')) => (&text[..at], &text[at..]),
        _ => (text, "s"),
    };
    let count: u64 = digits
        .parse()
        .map_err(|_| format!("{text:?} is not a length of time (30s, 10m, 2h, 7d)"))?;
    let seconds = match unit {
        "m" => count.checked_mul(60),
        "h" => count.checked_mul(3600),
        "d" => count.checked_mul(86_400),
        _ => Some(count),
    }
    .filter(|seconds| *seconds > 0)
    .ok_or_else(|| format!("{text:?} is not a positive length of time"))?;
    Ok(std::time::Duration::from_secs(seconds))
}

/// The one grant a peer holds when each of `grants` applies to it: every permission and root of
/// each, and the programs of each. A grant that lists no programs lets its peer run any, so the
/// union runs any; otherwise it runs those the grants name between them.
#[must_use]
pub fn union<'a>(grants: impl IntoIterator<Item = &'a Grant>) -> Grant {
    let mut merged = Grant::none();
    let mut programs = BTreeSet::new();
    let mut any = false;
    for grant in grants {
        merged = merged.merged_with(grant);
        if runs_programs(grant) {
            if grant.restricts_programs() {
                programs.extend(grant.programs().iter().cloned());
            } else {
                any = true;
            }
        }
    }
    if any {
        merged.with_programs(Vec::<String>::new())
    } else {
        merged.with_programs(programs)
    }
}
