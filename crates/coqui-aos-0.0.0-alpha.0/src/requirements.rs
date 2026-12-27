//! The lines of a Python requirements file as pip reads them, and the grammar a line must match
//! (`spec/v0/runtime.md#runtime`). Everything that looks at a requirements file reads it through
//! [`requirement_lines`] and [`split_options`], so no two answers about one file come from two
//! readings of it.

use super::error::{Class, Error};

/// The endings pip takes for an archive's, so that `tool.whl` and `tool==1+a.zip` are files.
const ARCHIVES: [&str; 12] = [
    ".whl",
    ".zip",
    ".tar",
    ".tgz",
    ".tbz",
    ".txz",
    ".tlz",
    ".tar.gz",
    ".tar.bz2",
    ".tar.xz",
    ".tar.lz",
    ".tar.lzma",
];

/// The version operators, a longer one before the one it starts with.
const OPERATORS: [&str; 8] = ["===", "~=", "==", "!=", "<=", ">=", "<", ">"];

const BLANKS: [char; 2] = [' ', '\t'];

/// One requirement of a file.
struct Requirement<'a> {
    /// The package's name, normalized as PEP 503 does.
    name: String,
    /// Its version clauses, each an operator and a version.
    clauses: Vec<(&'a str, &'a str)>,
    /// Its hashes, each `algorithm:digest`.
    hashes: Vec<&'a str>,
}

/// White space as Python's `str.isspace` has it.
fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// Where Python's `str.splitlines` ends a line.
fn ends_line(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// The next line of `rest`, which moves past its end.
fn next_line<'a>(rest: &mut &'a str) -> Option<&'a str> {
    if rest.is_empty() {
        return None;
    }
    let (line, after) = rest.split_at(rest.find(ends_line).unwrap_or(rest.len()));
    *rest = after.strip_prefix("\r\n").unwrap_or_else(|| {
        let mut after = after.chars();
        after.next();
        after.as_str()
    });
    Some(line)
}

/// Each line pip acts on, with the number of the line it starts on.
///
/// A line ends at every boundary `str.splitlines` knows. One that ends in a backslash continues in
/// the next, unless it is only a comment. A comment starts at a `#` that opens the line or follows
/// white space. What is left is trimmed, and a line with nothing left is dropped. A byte-order mark
/// that opens the text is dropped first, as pip drops it.
pub(crate) fn requirement_lines(text: &str) -> Vec<(usize, String)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut found = Vec::new();
    let mut keep = |number: usize, line: &str| {
        let mut after_space = true;
        let end = line.char_indices().find(|(_, c)| {
            let comment = *c == '#' && after_space;
            after_space = is_space(*c);
            comment
        });
        let line = line[..end.map_or(line.len(), |(at, _)| at)].trim_matches(is_space);
        if !line.is_empty() {
            found.push((number, line.to_owned()));
        }
    };
    let mut held: Option<(usize, String)> = None;
    let mut rest = text;
    let mut number = 0;
    while let Some(line) = next_line(&mut rest) {
        number += 1;
        let comment = line.trim_start_matches(is_space).starts_with('#');
        let (first, mut joined) = held.take().unwrap_or((number, String::new()));
        match line.strip_suffix('\\') {
            Some(line) if !comment => {
                joined.push_str(line);
                held = Some((first, joined));
            }
            _ => {
                if comment {
                    // White space before a comment line keeps its `#` a comment once joined.
                    joined.push(' ');
                }
                joined.push_str(line);
                keep(first, &joined);
            }
        }
    }
    if let Some((first, joined)) = held {
        keep(first, &joined);
    }
    found
}

/// A line's requirement and its options, which start at the first `-` that opens the line or
/// follows a space: pip looks no further than that, not even for a quotation mark.
fn split_options(line: &str) -> (&str, Vec<&str>) {
    let at = if line.starts_with('-') {
        0
    } else if let Some(at) = line.find(" -") {
        at + 1
    } else {
        return (line, Vec::new());
    };
    let options = line[at..]
        .split(BLANKS)
        .filter(|option| !option.is_empty())
        .collect();
    (line[..at].trim_matches(BLANKS), options)
}

fn is_hash_option(option: &str) -> bool {
    option
        .strip_prefix("--hash")
        .is_some_and(|value| value.is_empty() || value.starts_with('='))
}

/// Whether pip finds a hash on the line, of any algorithm: one is enough for it to check every
/// requirement of the file.
pub(crate) fn carries_hash(line: &str) -> bool {
    split_options(line)
        .1
        .iter()
        .any(|option| is_hash_option(option))
}

/// `text` split after its leading characters that `part` accepts.
fn take(text: &str, part: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(|c| !part(c)).unwrap_or(text.len()))
}

fn skip_blank(text: &str) -> &str {
    text.trim_start_matches(BLANKS)
}

/// The package or extra name `text` starts with, and what follows it.
fn name(text: &str) -> Option<(&str, &str)> {
    let (name, rest) = take(text, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
    });
    let bounded = |c: char| c.is_ascii_alphanumeric();
    (name.starts_with(bounded) && name.ends_with(bounded)).then_some((name, rest))
}

/// What follows the bracketed extras whose `[` came before `text`. `[]` is no extra.
fn after_extras(mut text: &str) -> Option<&str> {
    if let Some(rest) = skip_blank(text).strip_prefix(']') {
        return Some(rest);
    }
    loop {
        let rest = skip_blank(name(skip_blank(text))?.1);
        if let Some(rest) = rest.strip_prefix(']') {
            return Some(rest);
        }
        text = rest.strip_prefix(',')?;
    }
}

fn operator(text: &str) -> Option<(&str, &str)> {
    let operator = OPERATORS
        .iter()
        .find(|operator| text.starts_with(**operator))?;
    Some(text.split_at(operator.len()))
}

/// The version clauses `text` is, none for no text, or `None` when it is something else.
fn clauses(mut text: &str) -> Option<Vec<(&str, &str)>> {
    let mut found = Vec::new();
    if text.is_empty() {
        return Some(found);
    }
    loop {
        let (operator, rest) = operator(skip_blank(text))?;
        let (version, rest) = take(skip_blank(rest), |c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '*' | '+' | '!' | '-')
        });
        if version.is_empty() {
            return None;
        }
        found.push((operator, version));
        let rest = skip_blank(rest);
        if rest.is_empty() {
            return Some(found);
        }
        text = rest.strip_prefix(',')?;
    }
}

/// The version clauses `text` is, bare or in parentheses as PEP 508 allows, or `None`.
fn versions(text: &str) -> Option<Vec<(&str, &str)>> {
    match text.strip_prefix('(') {
        Some(inner) => clauses(inner.strip_suffix(')')?.trim_matches(BLANKS)),
        None => clauses(text),
    }
}

/// The `algorithm:digest` of each `--hash` option, written with `=` or a space.
fn hashes<'a>(options: &[&'a str]) -> Result<Vec<&'a str>, &'static str> {
    let mut found = Vec::new();
    let mut options = options.iter();
    while let Some(option) = options.next() {
        found.push(match option.strip_prefix("--hash") {
            Some("") => options
                .next()
                .copied()
                .ok_or("a hash that is not an algorithm and a digest")?,
            Some(value) if value.starts_with('=') => &value[1..],
            _ => return Err("an option other than --hash"),
        });
    }
    let digest = |hash: &&str| {
        hash.split_once(':').is_some_and(|(algorithm, digest)| {
            !algorithm.is_empty()
                && algorithm.bytes().all(|b| b.is_ascii_alphanumeric())
                && !digest.is_empty()
        })
    };
    if found.iter().all(digest) {
        Ok(found)
    } else {
        Err("a hash that is not an algorithm and a digest")
    }
}

/// Whether `hash` is `sha256:` and 64 hexadecimal digits, the only hash a lock takes.
fn is_lock_hash(hash: &str) -> bool {
    hash.strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `text` holds `${NAME}` with `NAME` of capitals, digits and `_`: the only variable pip
/// expands.
fn has_variable(text: &str) -> bool {
    text.match_indices("${").any(|(at, _)| {
        let (name, rest) = take(&text[at + 2..], |c| {
            c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'
        });
        !name.is_empty() && rest.starts_with('}')
    })
}

/// The word `text` starts with, empty for none, and what follows it.
fn word(text: &str) -> (&str, &str) {
    if text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        take(text, |c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '.')
        })
    } else {
        ("", text)
    }
}

/// What follows the quoted text `text` starts with. It holds any character but its own quotation
/// mark, as pip's parser reads it.
fn after_quoted(text: &str) -> Option<&str> {
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let (_, rest) = take(&text[1..], |c| c != quote);
    rest.strip_prefix(quote)
}

/// Whether `text` is an environment marker: comparisons joined by `and` and `or`, in parentheses
/// or not. The names of the variables are left to pip.
fn is_marker(text: &str) -> bool {
    enum Wanted {
        Value,
        Operator,
        OtherValue,
        Joint,
    }
    let mut depth = 0_usize;
    let mut wanted = Wanted::Value;
    let mut text = skip_blank(text);
    while !text.is_empty() {
        let (token, after) = word(text);
        let rest = match wanted {
            Wanted::Value if text.starts_with('(') => {
                depth += 1;
                &text[1..]
            }
            Wanted::Value | Wanted::OtherValue => {
                let rest = match after_quoted(text) {
                    Some(rest) => rest,
                    None if matches!(token, "" | "and" | "or" | "in" | "not") => return false,
                    None => after,
                };
                wanted = if matches!(wanted, Wanted::Value) {
                    Wanted::Operator
                } else {
                    Wanted::Joint
                };
                rest
            }
            Wanted::Operator => {
                let rest = if let Some((_, rest)) = operator(text) {
                    rest
                } else if token == "in" {
                    after
                } else if let ("not", ("in", rest)) = (token, word(skip_blank(after))) {
                    rest
                } else {
                    return false;
                };
                wanted = Wanted::OtherValue;
                rest
            }
            Wanted::Joint if text.starts_with(')') && depth > 0 => {
                depth -= 1;
                &text[1..]
            }
            Wanted::Joint if matches!(token, "and" | "or") => {
                wanted = Wanted::Value;
                after
            }
            Wanted::Joint => return false,
        };
        text = skip_blank(rest);
    }
    matches!(wanted, Wanted::Joint) && depth == 0
}

/// One of [`requirement_lines`] as `name[extras] clauses ; marker` and its hashes, or why it is
/// anything else, in words that hold none of its text.
fn parse_requirement(line: &str) -> Result<Requirement<'_>, &'static str> {
    const SHAPE: &str = "not a name with its extras, versions and marker";
    let (text, options) = split_options(line);
    if text.is_empty() {
        return Err("an option, and only requirements are read");
    }
    let (wanted, marker) = match text.split_once(';') {
        Some((wanted, marker)) => (wanted, Some(marker)),
        None => (text, None),
    };
    let wanted = wanted.trim_end_matches(BLANKS);
    // A marker's quoted string may hold `@` or `://`; before the marker they make a URL.
    if wanted.contains("://") || wanted.contains('@') {
        return Err("a direct URL");
    }
    let hashes = hashes(&options)?;
    if has_variable(line) {
        return Err("a variable, which pip would expand");
    }
    if wanted.contains(['/', '\\']) || wanted.starts_with('.') {
        return Err("a path");
    }
    let (name, rest) = name(wanted).ok_or(SHAPE)?;
    let rest = skip_blank(rest);
    let rest = match rest.strip_prefix('[') {
        Some(extras) => skip_blank(after_extras(extras).ok_or(SHAPE)?),
        None => rest,
    };
    let clauses = versions(rest).ok_or(SHAPE)?;
    if marker.is_some_and(|marker| !is_marker(marker)) {
        return Err(SHAPE);
    }
    let file = if clauses.is_empty() { name } else { wanted }.to_ascii_lowercase();
    if ARCHIVES.iter().any(|ending| file.ends_with(ending)) {
        return Err("the name of an archive, which pip would install as a file");
    }
    let mut normalized = String::with_capacity(name.len());
    for c in name.chars() {
        if !matches!(c, '-' | '_' | '.') {
            normalized.push(c.to_ascii_lowercase());
        } else if !normalized.ends_with('-') {
            normalized.push('-');
        }
    }
    Ok(Requirement {
        name: normalized,
        clauses,
        hashes,
    })
}

/// The normalized name and version of each requirement whose first clause pins it, with `==` or
/// `===`. A line that is no requirement is left out: [`check_requirements`] refuses its file.
pub(crate) fn pinned_versions(text: &str) -> Vec<(String, String)> {
    requirement_lines(text)
        .iter()
        .filter_map(|(_, line)| {
            let found = parse_requirement(line).ok()?;
            match found.clauses.first() {
                Some(("==" | "===", version)) => Some((found.name, (*version).to_owned())),
                _ => None,
            }
        })
        .collect()
}

/// Refuses a requirements file before pip reads it, unless every line is a requirement
/// (`name[extras] versions ; marker`, with `--hash` options) or a comment.
///
/// pip would otherwise follow `-r` and `-c`, change the index, expand a variable or install a URL,
/// a path or an archive. In a `locked` file each requirement also has exactly one version clause,
/// an `==`, and at least one hash, and every hash is `sha256:` and 64 hexadecimal digits.
///
/// # Errors
///
/// An [`Error`] of class `invalid-requirements` on the first line that is refused, with the reason
/// as its subject and the line's number; the line's text, which may hold a credential, is never
/// quoted.
pub fn check_requirements(text: &str, locked: bool) -> Result<(), Error> {
    let refused =
        |why: &str, number: usize| Error::new(Class::InvalidRequirements, why).on_line(number);
    for (number, line) in requirement_lines(text) {
        let found = parse_requirement(&line).map_err(|why| refused(why, number))?;
        if locked && !matches!(found.clauses[..], [("==", _)]) {
            return Err(refused("a requirement not pinned with ==", number));
        }
        if locked && found.hashes.is_empty() {
            return Err(refused("a requirement without a hash", number));
        }
        if locked && !found.hashes.iter().all(|hash| is_lock_hash(hash)) {
            return Err(refused(
                "a hash that is not sha256: and 64 hexadecimal digits",
                number,
            ));
        }
    }
    Ok(())
}
