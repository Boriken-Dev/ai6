//! The secrets a provider's settings name by the mark of its schema (`x-secret-name`): the environment variable a
//! Source reads its token from. Where the value goes is said by the settings the schema marks as a destination.

use ai6::guatiao::schema::read::{FieldRef, Kind, SchemaRef};
use ai6::guatiao::{List, Map, TryAsRef, Value};
use ai6::providers::{ASK_THIS_MACHINE, asked_at};
use ai6::{ConfigRecord, StoredRecord};

use super::{Goes, Naming, Told, Why, addresses, table, text};
use crate::config_secrets::{Described, each_described, undeclared};

/// The kind whose settings may name a variable though no host describes the provider.
const SOURCE: &str = "ai6_source";
/// How deep a schema is read; past it a mark can't be ruled out.
const DEPTH: usize = 16;

/// The secrets that the settings of `definition`, a record of `record`, name.
pub(super) fn named_by_settings(
    record: ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<Naming> {
    let mut found = Vec::new();
    if record == ConfigRecord::Secret {
        return found;
    }
    if record == ConfigRecord::SecretProvider {
        found.extend(asks_here(definition));
    }
    each_described(
        record,
        &mut definition.clone(),
        reports,
        &mut |held, described| {
            let place: Vec<String> = match held.place.as_deref() {
                Some("") => Vec::new(),
                Some(place) => vec![place.to_owned()],
                // An entry of a list has no name; its settings are told apart by what they hold.
                None => vec![held.kind.to_owned()],
            };
            let mut settings = held.settings.clone();
            for own in &held.own {
                settings.remove(own);
            }
            let named: Vec<(Vec<String>, String, bool)> = described
                .schemas
                .iter()
                .flat_map(|schema| names(schema, &settings))
                .collect();
            let at = |steps: &[String]| [&place[..], steps].concat();
            if record == ConfigRecord::SecretProvider {
                found.push(asks(described, &settings));
            }
            if !described.all && held.kind == SOURCE {
                let goes = goes(described, &settings, true);
                if !settings.is_empty() {
                    found.push(Naming {
                        secret: None,
                        written: None,
                        steps: at(&[]),
                        told: Some(Told {
                            goes,
                            why: Why::Unread,
                            by_default: false,
                            chosen: Goes::default(),
                        }),
                    });
                }
                return;
            }
            if named.is_empty() {
                return;
            }
            let goes = goes(described, &settings, false);
            let sent_by_default = is_default(described, &settings);
            let chosen = chosen(described, &settings);
            for (steps, name, default) in named {
                let naming = Naming {
                    secret: Some(name),
                    written: None,
                    steps: at(&steps),
                    told: Some(Told {
                        goes: goes.clone(),
                        why: Why::Setting,
                        by_default: default && sent_by_default,
                        chosen: chosen.clone(),
                    }),
                };
                if !found.iter().any(|held: &Naming| held.is_like(&naming)) {
                    found.push(naming);
                }
            }
        },
    );
    found
}

/// Where a secret provider with `settings` asks, whether or not one of them names a secret: whoever answers there says
/// what every secret read through the record is.
fn asks(described: &Described<'_>, settings: &Map) -> Naming {
    let asked = asked_at(
        &described.named.join(", "),
        false,
        settings,
        &described.schemas,
    );
    let goes = Goes {
        marked: addresses_of(&asked.says),
        beside: addresses_of(&asked.may_say),
    };
    Naming {
        secret: None,
        written: None,
        steps: vec!["provider".to_owned()],
        told: Some(Told {
            chosen: goes.clone(),
            goes,
            why: Why::Asks,
            by_default: false,
        }),
    }
}

/// The place of a secret provider's record that lets the Guácara on the Station's machine be asked, if it is on. Who that
/// is beside another address is [`asks`]'.
fn asks_here(definition: &StoredRecord) -> Option<Naming> {
    let on = definition.get(ASK_THIS_MACHINE)?;
    if !bool::try_from(on).unwrap_or(false) {
        return None;
    }
    let mut goes = Goes::default();
    goes.marked.set(ASK_THIS_MACHINE, true);
    Some(Naming {
        secret: None,
        written: None,
        steps: vec![ASK_THIS_MACHINE.to_owned()],
        told: Some(Told {
            chosen: goes.clone(),
            goes,
            why: Why::AsksHere,
            by_default: false,
        }),
    })
}

fn fields(schema: &Value) -> Vec<FieldRef<'_>> {
    SchemaRef::new(schema)
        .into_iter()
        .flat_map(|schema| schema.fields().collect::<Vec<_>>())
        .collect()
}

/// Every name that `settings`, or the defaults of `schema`, give a field marked as naming a secret, with the keys that
/// lead to it and whether it is the default.
fn names(schema: &Value, settings: &Map) -> Vec<(Vec<String>, String, bool)> {
    let mut found = Vec::new();
    for field in fields(schema) {
        let mut steps = vec![field.key().to_owned()];
        match settings.get(field.key()) {
            Some(value) => {
                let mut held = Vec::new();
                names_below(&field, value, &mut steps, &mut held, 0);
                found.extend(held.into_iter().map(|(steps, name)| {
                    let default = field.default().and_then(text) == Some(name.as_str());
                    (steps, name, default)
                }));
            }
            None => {
                if field.is_secret_name()
                    && let Some(name) = field.default().and_then(text)
                    && !name.is_empty()
                {
                    found.push((steps, name.to_owned(), true));
                }
            }
        }
    }
    found
}

/// The texts of `value` that `field`, or a field inside it, marks as naming a secret.
fn names_below(
    field: &FieldRef<'_>,
    value: &Value,
    steps: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, String)>,
    depth: usize,
) {
    if field.is_secret_name() || depth >= DEPTH {
        texts(value, steps, found);
    } else {
        names_in_kind(field.kind(), value, steps, found, depth + 1);
    }
}

fn names_in_kind(
    kind: Kind<'_>,
    value: &Value,
    steps: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, String)>,
    depth: usize,
) {
    if depth >= DEPTH {
        return texts(value, steps, found);
    }
    for inner in kind.alternatives() {
        names_in_kind(inner, value, steps, found, depth + 1);
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        for (at, item) in items.iter().enumerate() {
            steps.push(at.to_string());
            if let Kind::List { items, .. } = kind
                && let Some(field) = FieldRef::new("", items)
            {
                names_below(&field, item, steps, found, depth + 1);
            }
            steps.pop();
        }
    }
    let Some(held) = table(value) else {
        return;
    };
    let mut declared: Vec<FieldRef<'_>> = kind.fields().collect();
    declared.extend(kind.arms().flat_map(|arm| arm.fields().collect::<Vec<_>>()));
    for entry in held.iter() {
        steps.push(entry.key().to_owned());
        let mut known = false;
        for field in declared.iter().filter(|field| field.key() == entry.key()) {
            known = true;
            names_below(field, entry.value(), steps, found, depth + 1);
        }
        if !known
            && let Kind::MapOf(map) = kind
            && let Some(values) = table(map).and_then(|map| map.get("additionalProperties"))
            && let Some(field) = FieldRef::new("", values)
        {
            names_below(&field, entry.value(), steps, found, depth + 1);
        }
        steps.pop();
    }
}

fn texts(value: &Value, steps: &mut Vec<String>, found: &mut Vec<(Vec<String>, String)>) {
    if let Some(name) = text(value) {
        if !name.is_empty() {
            found.push((steps.clone(), name.to_owned()));
        }
    } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        for (at, item) in items.iter().enumerate() {
            steps.push(at.to_string());
            texts(item, steps, found);
            steps.pop();
        }
    } else if let Some(held) = table(value) {
        for entry in held.iter() {
            steps.push(entry.key().to_owned());
            texts(entry.value(), steps, found);
            steps.pop();
        }
    }
}

/// Whether `field`, or a field inside it, is marked as one that decides who receives a secret.
pub(crate) fn says_where(field: &FieldRef<'_>, depth: usize) -> bool {
    fn kind_says(kind: Kind<'_>, depth: usize) -> bool {
        let below = |value: &Value| {
            FieldRef::new("", value).is_some_and(|field| says_where(&field, depth + 1))
        };
        depth >= DEPTH
            || kind.fields().any(|field| says_where(&field, depth + 1))
            || kind
                .arms()
                .any(|arm| arm.fields().any(|field| says_where(&field, depth + 1)))
            || kind.alternatives().any(|kind| kind_says(kind, depth + 1))
            || match kind {
                Kind::List { items, .. } => below(items),
                Kind::MapOf(map) => table(map)
                    .and_then(|map| map.get("additionalProperties"))
                    .is_some_and(below),
                _ => false,
            }
    }
    field.destination().is_some() || kind_says(field.kind(), depth)
}

/// The settings that say where a secret named in `settings` goes: those a schema marks, each as it is written or by its
/// default, or every one where no schema marks any; and what no schema declares. With `unread` all of them count.
fn goes(described: &Described<'_>, settings: &Map, unread: bool) -> Goes {
    let mut goes = Goes::default();
    goes.marked
        .set("provider", described.named.join(", ").as_str());
    if unread {
        goes.beside = addresses_of(settings);
        return goes;
    }
    for schema in &described.schemas {
        let fields = fields(schema);
        let marked: Vec<&FieldRef<'_>> =
            fields.iter().filter(|field| says_where(field, 0)).collect();
        for field in &marked {
            if let Some(value) = settings.get(field.key()).or_else(|| field.default()) {
                goes.marked.set(field.key(), addresses(value));
            }
        }
        if marked.is_empty() {
            for field in fields.iter().filter(|field| !field.is_secret_name()) {
                if let Some(value) = settings.get(field.key()) {
                    goes.beside.set(field.key(), addresses(value));
                }
            }
        }
    }
    for entry in addresses_of(&undeclared(settings, &described.schemas)).iter() {
        goes.beside.set(entry.key(), entry.value().clone());
    }
    goes
}

/// `settings` without its credentials.
fn addresses_of(settings: &Map) -> Map {
    table(&addresses(&Value::from(settings.clone())))
        .cloned()
        .unwrap_or_default()
}

/// What of [`goes`] is not the provider's own default, beside the provider's name: the same after the provider gains
/// a setting nobody has set.
fn chosen(described: &Described<'_>, settings: &Map) -> Goes {
    let untold = goes(described, &Map::new(), false);
    let told = goes(described, settings, false);
    let mut chosen = Goes {
        marked: Map::new(),
        beside: told.beside,
    };
    for entry in told.marked.iter() {
        if entry.key() == "provider" || untold.marked.get(entry.key()) != Some(entry.value()) {
            chosen.marked.set(entry.key(), entry.value().clone());
        }
    }
    chosen
}

/// Whether `settings` leave where a secret goes to the provider itself: nothing that says so differs from its default.
fn is_default(described: &Described<'_>, settings: &Map) -> bool {
    let untold = goes(described, &Map::new(), false);
    let told = goes(described, settings, false);
    told.beside.is_empty() && told.marked == untold.marked
}
