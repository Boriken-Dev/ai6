//! What a null reads as at a field that takes a number or one word, found by reading the record.
//!
//! A form shows the word of a field's one-word choice ("No limit") for a stored null, and a save
//! writes it. That is right where the record's own type reads a null as the word (`Limit`), and
//! wrong where the type reads it as a key not given, so the default applies: opening and saving
//! such a record would lift a limit. Which of the two a field does is the type's, so it is
//! found by reading the record both ways, and written into the schema the app gets as
//! [`NULL_READS`]: the word, or [`AS_DEFAULT`].

use guatiao::{List, Map, TryAsMut, TryAsRef, Value};

/// The schema keyword that says what a null at the field reads as.
pub(crate) const NULL_READS: &str = "x-null-reads-as";
/// The value of [`NULL_READS`] for a field whose null is a key not given.
pub(crate) const AS_DEFAULT: &str = "default";

/// One step down a schema.
#[derive(Clone, Debug)]
enum Step {
    Key(String),
    Item,
    Entry,
}

/// A record read through its type and written again, or the refusal.
pub(crate) type Reader<'a> = &'a dyn Fn(&Value) -> Result<Value, String>;

/// The member `key` of `node`, when it is a map that has one.
fn member<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    TryAsRef::<Map>::try_as_ref(node)?.get(key)
}

fn text<'a>(node: &'a Value, key: &str) -> Option<&'a str> {
    TryAsRef::<str>::try_as_ref(member(node, key)?)
}

fn list<'a>(node: &'a Value, key: &str) -> Option<&'a List> {
    TryAsRef::<List>::try_as_ref(member(node, key)?)
}

fn is_map(node: &Value) -> bool {
    TryAsRef::<Map>::try_as_ref(node).is_some()
}

/// The one word a field's choice offers beside another arm, when it has one.
pub(crate) fn lifted_word(node: &Value) -> Option<&str> {
    let arms = list(node, "anyOf")?;
    let mut words = arms.iter().filter_map(|arm| {
        let choices = list(arm, "enum")?;
        let word = TryAsRef::<str>::try_as_ref(choices.first()?)?;
        (choices.len() == 1).then_some(word)
    });
    let word = words.next()?;
    (words.next().is_none() && arms.len() >= 2).then_some(word)
}

/// Where `node` holds a map under `keyword`: itself, or the first arm of its choice that does.
fn inner<'a>(node: &'a Value, keyword: &str) -> Option<&'a Value> {
    let held = |node: &'a Value| member(node, keyword).filter(|inner| is_map(inner));
    held(node).or_else(|| list(node, "anyOf")?.iter().find_map(held))
}

fn child<'a>(node: &'a Value, step: &Step) -> Option<&'a Value> {
    match step {
        Step::Key(key) => member(inner(node, "properties")?, key),
        Step::Item => inner(node, "items"),
        Step::Entry => inner(node, "additionalProperties"),
    }
}

fn fields(node: &Value, path: &mut Vec<Step>, found: &mut Vec<(Vec<Step>, String)>) {
    let properties = inner(node, "properties").and_then(TryAsRef::<Map>::try_as_ref);
    for entry in properties.into_iter().flat_map(Map::iter) {
        path.push(Step::Key(entry.key().to_owned()));
        if let Some(word) = lifted_word(entry.value()) {
            found.push((path.clone(), word.to_owned()));
        }
        fields(entry.value(), path, found);
        path.pop();
    }
    for (keyword, step) in [("items", Step::Item), ("additionalProperties", Step::Entry)] {
        if let Some(below) = inner(node, keyword) {
            path.push(step);
            fields(below, path, found);
            path.pop();
        }
    }
}

/// A value of the least kind the schema accepts, for a key the record requires.
fn least(node: &Value) -> Value {
    if let Some(default) = member(node, "default") {
        return default.clone();
    }
    if let Some(first) = list(node, "enum").and_then(|choices| choices.first()) {
        return first.clone();
    }
    if let Some(arms) = list(node, "anyOf") {
        let arm = arms.iter().find(|arm| text(arm, "type") != Some("null"));
        return arm.map_or_else(Value::null, least);
    }
    match text(node, "type") {
        Some("string") => Value::from("x"),
        Some("integer" | "number") => {
            member(node, "minimum").map_or_else(|| Value::from(0_i64), Clone::clone)
        }
        Some("boolean") => Value::from(false),
        Some("array") => Value::from(List::new()),
        Some("object") => Value::from(required(node)),
        _ => Value::null(),
    }
}

/// The keys `node` requires, each with the least value its field accepts.
fn required(node: &Value) -> Map {
    let mut made = Map::new();
    let arms = list(node, "anyOf")
        .into_iter()
        .flat_map(|items| items.iter());
    let holder = std::iter::once(node)
        .chain(arms)
        .find(|node| member(node, "properties").is_some_and(is_map));
    let Some(holder) = holder else {
        return made;
    };
    for name in list(holder, "required")
        .into_iter()
        .flat_map(|items| items.iter())
    {
        if let Some(name) = TryAsRef::<str>::try_as_ref(name)
            && let Some(field) = child(holder, &Step::Key(name.to_owned()))
        {
            made.set(name, least(field));
        }
    }
    made
}

/// A record holding what it requires and the one `leaf` at `path`; `None` leaves the key out.
fn probe(node: &Value, path: &[Step], leaf: Option<&Value>) -> Option<Value> {
    let Some((step, rest)) = path.split_first() else {
        return leaf.cloned();
    };
    let held = probe(child(node, step)?, rest, leaf);
    Some(match step {
        Step::Key(key) => {
            let mut made = required(node);
            match held {
                Some(held) => made.set(key, held),
                None => {
                    made.discard(key);
                }
            }
            Value::from(made)
        }
        Step::Item => {
            let mut made = List::new();
            held.into_iter().for_each(|held| made.push(held));
            Value::from(made)
        }
        Step::Entry => {
            let mut made = Map::new();
            held.into_iter().for_each(|held| made.set("probe", held));
            Value::from(made)
        }
    })
}

/// What a null at `path` reads as: the word, [`AS_DEFAULT`], or nothing when the record cannot
/// be read both ways.
fn reading(root: &Value, path: &[Step], word: &str, read: Reader<'_>) -> Option<String> {
    let given = |leaf: Option<&Value>| read(&probe(root, path, leaf)?).ok();
    let null = given(Some(&Value::null()))?;
    let said = given(Some(&Value::from(word)))?;
    let absent = given(None)?;
    if null == absent {
        Some(AS_DEFAULT.to_owned())
    } else if null == said {
        Some(word.to_owned())
    } else {
        None
    }
}

fn place<'a>(node: &'a mut Value, path: &[Step]) -> Option<&'a mut Value> {
    let Some((step, rest)) = path.split_first() else {
        return Some(node);
    };
    let keyword = match step {
        Step::Key(_) => "properties",
        Step::Item => "items",
        Step::Entry => "additionalProperties",
    };
    let held = |node: &Value| member(node, keyword).is_some_and(is_map);
    let holder = if held(node) {
        node
    } else {
        let arms = TryAsMut::<Map>::try_as_mut(node)?.get_mut("anyOf")?;
        TryAsMut::<List>::try_as_mut(arms)?
            .iter_mut()
            .find(|arm| held(arm))?
    };
    let below = TryAsMut::<Map>::try_as_mut(holder)?.get_mut(keyword)?;
    let next = match step {
        Step::Key(key) => TryAsMut::<Map>::try_as_mut(below)?.get_mut(key)?,
        Step::Item | Step::Entry => below,
    };
    place(next, rest)
}

/// Writes [`NULL_READS`] on every field of `schema` that offers one word beside another choice,
/// by reading `read`'s record with a null, the word and the key left out. Returns the paths of
/// the fields it could not find the answer for.
pub(crate) fn annotate(schema: &mut Value, read: Reader<'_>) -> Vec<String> {
    let mut found = Vec::new();
    fields(schema, &mut Vec::new(), &mut found);
    let mut unknown = Vec::new();
    for (path, word) in found {
        match reading(schema, &path, &word, read) {
            Some(answer) => {
                if let Some(node) = place(schema, &path).and_then(TryAsMut::<Map>::try_as_mut) {
                    node.set(NULL_READS, answer.as_str());
                }
            }
            None => {
                let named = path.iter().map(|step| match step {
                    Step::Key(key) => key.as_str(),
                    Step::Item => "[]",
                    Step::Entry => "[*]",
                });
                unknown.push(named.collect::<Vec<_>>().join("."));
            }
        }
    }
    unknown
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// `written` as guatiao's value.
    fn value(written: serde_json::Value) -> Value {
        guatiao_serde::from_serde(written).unwrap()
    }

    fn schema() -> Value {
        value(json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {"type": "string"},
                "burst": {
                    "anyOf": [
                        {"type": "integer", "minimum": 0},
                        {"type": "string", "enum": ["none"]}
                    ],
                    "default": 6
                },
                "routes": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "cap": {
                                "anyOf": [
                                    {"type": "integer"},
                                    {"type": "string", "enum": ["none"]}
                                ],
                                "default": 3
                            }
                        }
                    }
                }
            }
        }))
    }

    /// A reader that reads a null as the word, at `key` anywhere, and as a key not given elsewhere.
    fn null_is_the_word_at<'a>(key: &'a str) -> impl Fn(&Value) -> Result<Value, String> + 'a {
        fn read(value: &Value, key: &str) -> Value {
            if let Some(map) = TryAsRef::<Map>::try_as_ref(value) {
                let mut kept = Map::new();
                for entry in map {
                    let null = *entry.value() == Value::null();
                    if null && entry.key() == key {
                        kept.set(entry.key(), "none");
                    } else if !null {
                        kept.set(entry.key(), read(entry.value(), key));
                    }
                }
                Value::from(kept)
            } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
                let mut kept = List::new();
                items.iter().for_each(|item| kept.push(read(item, key)));
                Value::from(kept)
            } else {
                value.clone()
            }
        }
        move |value| {
            if member(value, "name").is_none() {
                return Err("name is required".to_owned());
            }
            Ok(read(value, key))
        }
    }

    #[test]
    fn a_field_whose_null_reads_as_the_word_says_so_and_one_whose_null_is_not_given_says_default() {
        let mut found = schema();
        let unknown = annotate(&mut found, &null_is_the_word_at("cap"));
        assert_eq!(unknown, Vec::<String>::new());
        let burst = child(&found, &Step::Key("burst".to_owned())).unwrap();
        assert_eq!(text(burst, NULL_READS), Some(AS_DEFAULT));
        let steps = [
            Step::Key("routes".to_owned()),
            Step::Item,
            Step::Key("cap".to_owned()),
        ];
        let cap = steps
            .iter()
            .fold(&found, |node, step| child(node, step).unwrap());
        assert_eq!(text(cap, NULL_READS), Some("none"));
    }

    #[test]
    fn a_field_the_record_cannot_be_read_with_is_named_and_left_unanswered() {
        let mut found = schema();
        let refuses = |_: &Value| Err("refused".to_owned());
        let unknown = annotate(&mut found, &refuses);
        assert_eq!(
            unknown,
            vec!["burst".to_owned(), "routes.[].cap".to_owned()]
        );
        let burst = child(&found, &Step::Key("burst".to_owned())).unwrap();
        assert!(member(burst, NULL_READS).is_none());
    }

    #[test]
    fn the_word_of_a_choice_is_found_only_beside_another_arm() {
        assert_eq!(
            lifted_word(child(&schema(), &Step::Key("burst".to_owned())).unwrap()),
            Some("none")
        );
        assert_eq!(
            lifted_word(&value(json!({"type": "string", "enum": ["a"]}))),
            None
        );
        assert_eq!(
            lifted_word(&value(json!({"anyOf": [{"enum": ["a"]}, {"enum": ["b"]}]}))),
            None
        );
    }
}
