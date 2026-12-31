//! Outer Office's models of what the gateway serves, written from the guatiao schemas of the shapes
//! in [`crate::wire`]: `clients/outer-office/lib/wire/*.g.dart`, one file for the board, one for
//! Missions and one for Stations, and beside them the table of the app's pages, the vocabularies and
//! the enums the app must know when it is built.
//!
//! A shape's object is a Dart class with a `fromJson`; an object inside it is a class of its own,
//! named for the one that holds it and the field. A schema that says nothing of a value's kind
//! (a type whose JSON is its own crate's to define) is held as the decoded `Object?`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use guatiao::schema::{FieldRef, KindRef, SchemaDoc, SchemaRef};
use guatiao::{Schema, Value};

use crate::wire::app_routes::{self, Kind, Page};
use crate::wire::assistant_events::{LinkStatus, PermissionMode, PermissionVerdict};
use crate::wire::assistant_proposals::ProposalConfirmStatus;
use crate::wire::vocabularies::{vocabularies, words_of};
use crate::wire::{
    Attention, BoardMission, BoardOperation, BoardQueueEntry, BoardRun, StationBoard,
};

/// Where the models are written, from the repository's root.
pub const DIR: &str = "clients/outer-office/lib/wire";

/// One generated file: its name, what it describes, and the shapes it holds.
struct File {
    name: &'static str,
    about: &'static str,
    shapes: Vec<(&'static str, Option<Value>)>,
    board_models: bool,
}

/// A shape's schema; a derive that cannot build it is a defect a test holds every shape to.
fn schema_of<T: Schema>() -> Option<Value> {
    T::schema().ok()
}

fn board_shapes() -> Vec<(&'static str, Option<Value>)> {
    vec![
        ("BoardRun", schema_of::<BoardRun>()),
        ("BoardOperation", schema_of::<BoardOperation>()),
        ("BoardQueueEntry", schema_of::<BoardQueueEntry>()),
    ]
}

fn files() -> Vec<File> {
    vec![
        File {
            name: "board.g.dart",
            board_models: false,
            about: "the board: Runs, the Operation tree and each Station's queue",
            shapes: board_shapes(),
        },
        File {
            name: "mission.g.dart",
            board_models: true,
            about: "Missions: the brief, each run, usage and where an unstarted Mission stands",
            shapes: vec![("BoardMission", schema_of::<BoardMission>())],
        },
        File {
            name: "station.g.dart",
            board_models: true,
            about: "Stations: the board of Stations, their Theaters, health and settings reports",
            shapes: vec![("StationBoard", schema_of::<StationBoard>())],
        },
    ]
}

/// Every generated file: its path from the repository's root and what it should hold.
///
/// # Errors
///
/// When a shape has no schema.
pub fn generated() -> Result<Vec<(String, String)>, String> {
    let mut all = models()?;
    all.push((format!("{DIR}/app_routes.g.dart"), route_table()));
    all.push((format!("{DIR}/vocabularies.g.dart"), words()?));
    all.push((format!("{DIR}/enums.g.dart"), enums()?));
    Ok(all)
}

const WRITTEN_BY: &str = "a test there fails when it differs.\n\
     // To write it: cargo run -p ai6 --features cli --example settings_reference\n\
     // dart format off\n";

/// A raw Dart string holding `text`.
///
/// # Errors
///
/// When `text` would end it.
pub(super) fn raw(text: &str) -> Result<String, String> {
    if text.contains("'''") {
        return Err("a generated document holds three quotes in a row".to_owned());
    }
    Ok(format!("r'''\n{}\n'''", text.trim_end()))
}

/// The vocabularies this version declares, as the document `GET /v1/user/schemas` answers.
fn words() -> Result<String, String> {
    let schema = vocabularies().map_err(|error| error.to_string())?;
    let json = serde_json::to_string_pretty(&schema).map_err(|error| error.to_string())?;
    Ok(format!(
        "// Generated from crates/ai6/src/wire/vocabularies.rs; {WRITTEN_BY}\n\
         /// The word lists of the version the app was built with, one enum schema for each.\n\
         const bundledVocabulariesJson = {};\n",
        raw(&json)?
    ))
}

/// A Dart enum of the words of `T`, spelled as the gateway spells them. A word this version does
/// not know is read as `unknown`, when the gateway says what it is to be taken for.
fn word_enum<T: Schema>(name: &str, about: &str, unknown: Option<&str>) -> Result<String, String> {
    let words = words_of::<T>().map_err(|error| error.to_string())?;
    let values: Vec<String> = words
        .iter()
        .map(|word| format!("  {}('{word}')", camel(word)))
        .collect();
    let (named, otherwise) = match unknown {
        Some(word) => (
            format!(
                "  /// The value the gateway spells [word]: null for none, [{0}] for one this\n  \
                 /// version does not know.\n  \
                 static {name}? named(Object? word) {{\n    if (word == null) return null;\n",
                camel(word)
            ),
            camel(word),
        ),
        None => (
            format!(
                "  /// The value the gateway spells [word], or null for none and for one this version\n  \
                 /// does not know.\n  \
                 static {name}? named(Object? word) {{\n"
            ),
            "null".to_owned(),
        ),
    };
    Ok(format!(
        "\n/// {about}\nenum {name} {{\n{};\n\n  const {name}(this.wire);\n\n  \
         /// The gateway's spelling.\n  final String wire;\n\n{named}    \
         for (final value in values) {{\n      if (value.wire == word) return value;\n    }}\n    \
         return {otherwise};\n  }}\n}}\n",
        values.join(",\n")
    ))
}

/// The permission modes, each with what the gateway lets through under it.
fn permission_modes() -> Result<String, String> {
    let values: Vec<String> = PermissionMode::ALL
        .iter()
        .map(|mode| {
            let kinds: Vec<String> = mode
                .lets_through()
                .iter()
                .map(|kind| format!("'{kind}'"))
                .collect();
            format!(
                "  {}('{}', {{{}}}, PermissionVerdict.{})",
                camel(mode.id()),
                mode.id(),
                kinds.join(", "),
                camel(&ai6_diptel::word_of(&mode.otherwise()))
            )
        })
        .collect();
    let order: Vec<String> = PermissionMode::MOST_ASKING_FIRST
        .iter()
        .map(|mode| camel(mode.id()))
        .collect();
    Ok(format!(
        "\n/// How an own agent's requests to use a tool are answered.\nenum PermissionMode {{\n{};\n\n  \
         const PermissionMode(this.wire, this.letsThrough, this.otherwise);\n\n  \
         /// The gateway's spelling.\n  final String wire;\n\n  \
         /// The kinds of tool, in ACP's words, let through without asking.\n  \
         final Set<String> letsThrough;\n\n  \
         /// What a request for any other kind gets.\n  final PermissionVerdict otherwise;\n\n  \
         /// What a request for a tool of [kind] gets.\n  \
         PermissionVerdict answers(String? kind) =>\n      \
         letsThrough.contains(kind) ? PermissionVerdict.allow : otherwise;\n\n  \
         /// Every mode, the one that asks the most before the agent acts first.\n  \
         static const mostAskingFirst = [{}];\n\n  \
         /// The mode the gateway spells [word], or null for none and for one this version does not\n  \
         /// know.\n  \
         static PermissionMode? named(Object? word) {{\n    \
         for (final value in values) {{\n      if (value.wire == word) return value;\n    }}\n    \
         return null;\n  }}\n}}\n",
        values.join(",\n"),
        order.join(", ")
    ))
}

/// The enums the app must know when it is built.
fn enums() -> Result<String, String> {
    let mut out = format!("// Generated from the enums of crates/ai6/src/wire; {WRITTEN_BY}");
    out.push_str(&word_enum::<PermissionVerdict>(
        "PermissionVerdict",
        "What a permission mode does with a request to use a tool.",
        None,
    )?);
    out.push_str(&permission_modes()?);
    out.push_str(&word_enum::<LinkStatus>(
        "LinkStatus",
        "Whether an own agent can be reached, as the gateway says it.",
        None,
    )?);
    out.push_str(&word_enum::<Attention>(
        "Attention",
        "What an item or a Run is for the person: it waits for them, or it is worth their look.",
        Some("worth_a_look"),
    )?);
    out.push_str(&word_enum::<ProposalConfirmStatus>(
        "ConfirmStatus",
        "What a Confirm of an outside assistant's proposal came to.",
        None,
    )?);
    Ok(out)
}

fn dart_words(words: &[&str]) -> String {
    let quoted: Vec<String> = words.iter().map(|word| format!("'{word}'")).collect();
    format!("[{}]", quoted.join(", "))
}

/// Each page's fields, and the lists the app names apart.
fn route_table() -> String {
    let mut out = format!(
        "// Generated from crates/ai6/src/wire/app_routes.rs; {WRITTEN_BY}\n\
         /// What a route's field holds.\n\
         enum RouteKind {{ identifier, text, states, list, oneOf }}\n\n\
         /// One field of a page's route.\n\
         class RouteField {{\n  const RouteField(this.name, this.kind, [this.words = const []]);\n\n  \
         final String name;\n  final RouteKind kind;\n\n  \
         /// The words a [RouteKind.oneOf] or [RouteKind.states] field takes.\n  \
         final List<String> words;\n}}\n"
    );
    for (name, about, words) in [
        (
            "boardStates",
            "The states of a Mission or Run on the board, in the board's order.",
            &app_routes::STATES[..],
        ),
        (
            "stationHubTabWords",
            "The tabs of a Station's hub, in order.",
            app_routes::STATION_TABS,
        ),
        (
            "agentHubTabWords",
            "The Agents page's two lists, then the tabs of an Agent's hub.",
            app_routes::AGENT_TABS,
        ),
        (
            "missionHubTabWords",
            "The tabs of a Mission's page, in order.",
            app_routes::MISSION_TABS,
        ),
        (
            "operationHubTabWords",
            "The tabs of an Operation's hub, in order.",
            app_routes::OPERATION_TABS,
        ),
        (
            "profileTabWords",
            "The tabs of a person's page, in order.",
            app_routes::PROFILE_TABS,
        ),
        (
            "systemSettingsSections",
            "The sections of the System settings page, in order.",
            app_routes::SYSTEM_SECTIONS,
        ),
    ] {
        let _ = writeln!(out, "\n/// {about}\nconst {name} = {};", dart_words(words));
    }
    out.push_str("\n/// Each page's fields, in link order, by the page's name.\nconst routeTable = <String, List<RouteField>>{\n");
    for page in Page::ALL {
        let _ = writeln!(out, "  '{}': [", page.name());
        for (name, kind) in page.fields() {
            let kind = match kind {
                Kind::Identifier => "RouteKind.identifier".to_owned(),
                Kind::Text => "RouteKind.text".to_owned(),
                Kind::States => format!("RouteKind.states, {}", dart_words(&app_routes::STATES)),
                Kind::List => "RouteKind.list".to_owned(),
                Kind::OneOf(words) => format!("RouteKind.oneOf, {}", dart_words(words)),
            };
            let _ = writeln!(out, "    RouteField('{name}', {kind}),");
        }
        out.push_str("  ],\n");
    }
    out.push_str("};\n");
    out
}

fn models() -> Result<Vec<(String, String)>, String> {
    files()
        .into_iter()
        .map(|file| {
            let mut out = format!(
                "// Generated from the shapes in crates/ai6/src/wire.rs, which describe {}; a test there\n\
                 // fails when it differs. To write it: cargo run -p ai6 --features cli --example settings_reference\n\
                 // dart format off\n",
                file.about
            );
            let mut emitted = BTreeMap::new();
            if file.board_models {
                out.push_str("\nimport 'board.g.dart';\n");
                emitted.extend(
                    board_shapes()
                        .into_iter()
                        .filter_map(|(name, schema)| Some((format!("Wire{name}"), schema?))),
                );
            }
            for (name, schema) in &file.shapes {
                let schema = schema.as_ref().ok_or_else(|| format!("{name} has no schema"))?;
                class(&mut out, &mut emitted, &format!("Wire{name}"), schema, false)?;
            }
            Ok((format!("{DIR}/{}", file.name), out))
        })
        .collect()
}

/// The settings value read by Outer Office, using the same binding as its configuration reader.
pub(super) fn oo_settings(schema: &Value) -> Result<String, String> {
    let mut out = String::new();
    class(&mut out, &mut BTreeMap::new(), "OoSettings", schema, true)?;
    // The settings file already includes the complete schema and its descriptions.
    Ok(out
        .split_inclusive('\n')
        .filter(|line| !line.trim_start().starts_with("///"))
        .collect())
}

/// Whether a choice between kinds lists null among them.
fn admits_null(kind: KindRef<'_>) -> bool {
    kind.alternatives().any(|arm| matches!(arm, KindRef::Null))
}

/// The one type a schema names besides `null`, whether it is written as a name or a list of them.
fn declared_type(schema: &Value) -> Option<String> {
    let doc = SchemaDoc::from_value(schema).ok()?;
    let named = doc.extra("type")?;
    if let Ok(name) = <&str>::try_from(named) {
        return Some(name.to_owned());
    }
    let names = <&[Value]>::try_from(named).ok()?;
    let mut present = names
        .iter()
        .filter_map(|name| <&str>::try_from(name).ok())
        .filter(|name| *name != "null");
    let only = present.next()?;
    present.next().is_none().then(|| only.to_owned())
}

fn camel(key: &str) -> String {
    let mut name = String::new();
    for (at, word) in key.split('_').enumerate() {
        let mut letters = word.chars();
        match (at, letters.next()) {
            (0, first) => name.extend(first),
            (_, first) => name.extend(first.map(|letter| letter.to_ascii_uppercase())),
        }
        name.push_str(letters.as_str());
    }
    const RESERVED: [&str; 16] = [
        "class", "default", "in", "is", "new", "null", "this", "var", "void", "with", "do", "if",
        "for", "switch", "case", "enum",
    ];
    if RESERVED.contains(&name.as_str()) {
        name.push_str("Value");
    }
    name
}

fn pascal(key: &str) -> String {
    let name = camel(key);
    let mut letters = name.chars();
    letters
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + letters.as_str())
        .unwrap_or_default()
}

/// `text` as doc comment lines at `indent`.
fn docs(out: &mut String, indent: &str, text: &str) {
    for line in text.lines() {
        let _ = writeln!(out, "{indent}/// {}", line.trim_end());
    }
}

/// The Dart type of a value of `kind` and the expression that reads it from `expr`, a decoded
/// JSON value that is not null. An object becomes the class `class` names.
fn decode(
    out: &mut String,
    emitted: &mut BTreeMap<String, Value>,
    kind: KindRef<'_>,
    expr: &str,
    class: &str,
    depth: usize,
) -> Result<(String, String), String> {
    let scalar = |name: &str| -> Option<(String, String)> {
        Some(match name {
            "string" => ("String".to_owned(), format!("{expr} as String")),
            "boolean" => ("bool".to_owned(), format!("{expr} as bool")),
            "integer" => ("int".to_owned(), format!("({expr} as num).toInt()")),
            "number" => ("double".to_owned(), format!("({expr} as num).toDouble()")),
            _ => return None,
        })
    };
    let open = || ("Object?".to_owned(), expr.to_owned());
    Ok(match kind {
        KindRef::Str { .. } => scalar("string").unwrap_or_else(open),
        KindRef::Bool => scalar("boolean").unwrap_or_else(open),
        KindRef::Int { .. } => scalar("integer").unwrap_or_else(open),
        KindRef::Float { .. } => scalar("number").unwrap_or_else(open),
        KindRef::Enum(choices) => declared_type(choices)
            .as_deref()
            .and_then(scalar)
            .unwrap_or_else(open),
        KindRef::List { .. } => {
            let name = format!("item{depth}");
            let (ty, read) = decode(out, emitted, kind.items(), &name, class, depth + 1)?;
            (
                format!("List<{ty}>"),
                format!("[for (final {name} in {expr} as List<dynamic>) {read}]"),
            )
        }
        KindRef::Tuple(_) => {
            let name = format!("item{depth}");
            (
                "List<Object?>".to_owned(),
                format!("[for (final {name} in {expr} as List<dynamic>) {name}]"),
            )
        }
        KindRef::MapOf(_) => {
            let (ty, read) = decode(out, emitted, kind.values(), "entry.value", class, depth + 1)?;
            (
                format!("Map<String, {ty}>"),
                format!(
                    "{{for (final entry in ({expr} as Map<String, dynamic>).entries) entry.key: {read}}}"
                ),
            )
        }
        KindRef::Map(object) => {
            class_of(out, emitted, class, object)?;
            (
                class.to_owned(),
                format!("{class}.fromJson({expr} as Map<String, dynamic>)"),
            )
        }
        KindRef::Variant { .. } => {
            return Err(format!("{class} is not an object with properties"));
        }
        KindRef::Union(_) => {
            if let Some(object) = external_variants(kind) {
                class_of(out, emitted, class, &object)?;
                (
                    class.to_owned(),
                    format!(
                        "{class}.fromJson(switch ({expr}) {{ final Map<String, dynamic> object => object, _ => const {{}} }})"
                    ),
                )
            } else {
                open()
            }
        }
        _ => open(),
    })
}

/// An externally tagged choice is a string for a unit variant and an object with one
/// variant key for a payload. Its Dart view has an optional property for each payload.
fn external_variants(choice: KindRef<'_>) -> Option<Value> {
    let mut object = SchemaDoc::new();
    object.set_extra("type", "object").ok()?;
    let mut any = false;
    for arm in choice.alternatives() {
        match arm {
            KindRef::Null => {}
            KindRef::Enum(unit) if declared_type(unit).as_deref() == Some("string") => {}
            KindRef::Map(payload) => {
                let fields: Vec<FieldRef<'_>> = SchemaRef::new(payload)?.fields().collect();
                let [field] = fields.as_slice() else {
                    return None;
                };
                if !field.is_required() || object.property(field.key()).is_some() {
                    return None;
                }
                let schema = SchemaDoc::from_value(field.as_value()).ok()?;
                object.insert_property(field.key(), schema, false);
                any = true;
            }
            _ => return None,
        }
    }
    if !any {
        return None;
    }
    object.to_value().ok()
}

/// Whether two objects hold the same properties, required in the same way.
fn same_properties(one: &Value, other: &Value) -> bool {
    let (Some(one), Some(other)) = (SchemaRef::new(one), SchemaRef::new(other)) else {
        return false;
    };
    let one: Vec<FieldRef<'_>> = one.fields().collect();
    let other: Vec<FieldRef<'_>> = other.fields().collect();
    one.len() == other.len()
        && one.iter().all(|field| {
            other.iter().any(|candidate| {
                candidate.key() == field.key()
                    && candidate.as_value() == field.as_value()
                    && candidate.is_required() == field.is_required()
            })
        })
}

fn class_of(
    out: &mut String,
    emitted: &mut BTreeMap<String, Value>,
    name: &str,
    object: &Value,
) -> Result<(), String> {
    if emitted.contains_key(name) {
        return Ok(());
    }
    // These are inline schemas without references. Field metadata describes the use of
    // the object, so compare its properties and required keys to reuse the same model.
    if let Some((other, _)) = emitted
        .iter()
        .find(|(_, schema)| same_properties(schema, object))
    {
        let _ = writeln!(out, "\ntypedef {name} = {other};");
        emitted.insert(name.to_owned(), object.clone());
        return Ok(());
    }
    class(out, emitted, name, object, false)
}

/// The class of an object's schema, and the classes of the objects inside it.
fn class(
    out: &mut String,
    emitted: &mut BTreeMap<String, Value>,
    name: &str,
    object: &Value,
    from_value: bool,
) -> Result<(), String> {
    emitted.insert(name.to_owned(), object.clone());
    let schema =
        SchemaRef::new(object).ok_or_else(|| format!("{name} is not an object with properties"))?;
    let mut nested = String::new();
    let mut params = String::new();
    let mut fields = String::new();
    let mut reads = String::new();
    for field in schema.fields() {
        let key = field.key();
        let kind = field.kind();
        let nullable = field.is_nullable() || admits_null(kind);
        let dart = camel(key);
        let class_name = format!("{name}{}", pascal(key));
        let source = format!("json['{key}']");
        let (ty, read) = decode(&mut nested, emitted, kind, &source, &class_name, 0)?;
        let collection = ty.starts_with("List<") || ty.starts_with("Map<");
        let open = ty == "Object?";
        let (declared, param, value) = if collection {
            let empty = if ty.starts_with("List<") { "[]" } else { "{}" };
            (
                ty.clone(),
                format!("    this.{dart} = const {empty},\n"),
                format!("{source} == null ? const {empty} : {read}"),
            )
        } else if open {
            (ty.clone(), format!("    this.{dart},\n"), source.clone())
        } else if field.is_required() && !nullable {
            (ty.clone(), format!("    required this.{dart},\n"), read)
        } else {
            (
                format!("{ty}?"),
                format!("    this.{dart},\n"),
                format!("{source} == null ? null : {read}"),
            )
        };
        docs(&mut fields, "  ", field.description());
        let _ = writeln!(fields, "  final {declared} {dart};\n");
        params.push_str(&param);
        let _ = writeln!(reads, "    {dart}: {value},");
    }
    out.push('\n');
    if schema.description().is_empty() {
        let _ = writeln!(out, "/// The `{name}` shape.");
    } else {
        docs(out, "", schema.description());
    }
    let _ = writeln!(out, "class {name} {{");
    if params.is_empty() {
        let _ = writeln!(out, "  const {name}();\n");
    } else {
        let _ = writeln!(out, "  const {name}({{\n{params}  }});\n");
    }
    out.push_str(&fields);
    if from_value {
        let _ = writeln!(
            out,
            "  factory {name}.fromValue(guatiao.Ref value) =>\n    {name}.fromJson(value.toDart() as Map<String, dynamic>);\n"
        );
    }
    let _ = writeln!(
        out,
        "  factory {name}.fromJson(Map<String, dynamic> json) => {name}(\n{reads}  );\n}}"
    );
    out.push_str(&nested);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dart_of(file: &str) -> String {
        generated()
            .unwrap()
            .into_iter()
            .find(|(path, _)| path.ends_with(file))
            .unwrap()
            .1
    }

    #[test]
    fn the_enums_are_the_words_of_their_rust_enums() {
        assert_eq!(
            words_of::<PermissionMode>().unwrap(),
            PermissionMode::ALL.map(PermissionMode::id)
        );
        let enums = dart_of("enums.g.dart");
        for line in [
            "  plan('plan', {'read', 'search', 'think'}, PermissionVerdict.refuse),",
            "  fullAccess('full_access', {}, PermissionVerdict.allow);",
            "  static const mostAskingFirst = [plan, manual, auto, fullAccess];",
            "  needsPerson('needs_person'),",
            "    return worthALook;",
            "  changed('changed');",
        ] {
            assert!(enums.contains(line), "{line}\n{enums}");
        }
    }

    #[test]
    fn every_shape_has_a_schema_and_becomes_a_class() {
        let board = dart_of("board.g.dart");
        assert!(board.contains("class WireBoardRun {"), "{board}");
        assert!(board.contains("class WireBoardQueueEntry {"), "{board}");
        let mission = dart_of("mission.g.dart");
        assert!(mission.contains("class WireBoardMission {"), "{mission}");
        assert!(
            mission.contains("class WireBoardMissionHistory {"),
            "{mission}"
        );
        let station = dart_of("station.g.dart");
        assert!(station.contains("class WireStationBoard {"), "{station}");
        assert!(
            station.contains("class WireStationBoardStations {"),
            "{station}"
        );
    }

    #[test]
    fn nested_run_history_has_generated_variants() {
        let mission = dart_of("mission.g.dart");
        assert!(mission.contains("final WireBoardMissionHistoryStartsHistory history;"));
        assert!(mission.contains("final String providerId;"));
    }

    #[test]
    fn nested_theater_requirements_and_probes_have_generated_types() {
        let station = dart_of("station.g.dart");
        assert!(station.contains("final WireStationBoardStationsTheatersRequires? requires;"));
        assert!(station.contains("final List<String> tools;"));
        assert!(station.contains("final Map<String, String> found;"));
        assert!(station.contains("final String requirement;"));
    }

    #[test]
    fn a_field_is_read_as_the_schema_says() {
        let board = dart_of("board.g.dart");
        for line in [
            "final String operationId;",
            "final String? state;",
            "final double? updatedAt;",
            "final List<String> exposure;",
            "operationId: json['operation_id'] as String,",
            "sequence: (json['sequence'] as num).toInt(),",
            "updatedAt: json['updated_at'] == null ? null : (json['updated_at'] as num).toDouble(),",
        ] {
            assert!(board.contains(line), "{line}\n{board}");
        }
    }

    #[test]
    fn a_name_is_dart_camel_case_and_a_reserved_word_is_not_used() {
        assert_eq!(camel("updated_at"), "updatedAt");
        assert_eq!(camel("default"), "defaultValue");
        assert_eq!(pascal("head_of_station"), "HeadOfStation");
    }
}
