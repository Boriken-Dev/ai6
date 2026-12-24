//! The shared memory tools' conformance cases run against AI6's tools.
//!
//! `tests/fixtures/memory-vectors/` holds coqui-acp's `vectors/memory/` as of its commit f488e80
//! (the spec is its `docs/memory.md`): a host, a state and one call per case, and the answer, the
//! state after, what the caller was exposed to, what the tool call showed and what was audited.
//! Each case runs the tool as the caller the case describes, over a file Registry holding the
//! case's memories as Reports, through the same entry point the gateway calls.
//!
//! Where AI6 differs on purpose from what the cases assume, the case is listed in
//! [`DIFFERENCES`] with the reason, and a listed case that starts to pass fails the test.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ai6::Limit;
use ai6::directorates::m::knowledge::{KnowledgeCaller, KnowledgeDiff, KnowledgeRight};
use ai6::directorates::m::reports::{ReportReader, ReportRules, ReportSettings};
use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::knowledge::{ReportQuery, matching};
use ai6::directorates::registry::limits::RegistryLimits;
use ai6::directorates::registry::logbook::Severity;
use ai6::directorates::registry::reports::{
    RETIRED, Report, ReportFiler, ReportFilter, ReportProposes, ReportScope, ReportState,
};
use ai6::directorates::registry::store::FileRegistry;
use serde_json::{Value, json};

use crate::moneypenny::{knowledge, mcp, memory};

const FILES: [(&str, &str); 10] = [
    (
        "exposure.json",
        include_str!("../../../tests/fixtures/memory-vectors/exposure.json"),
    ),
    (
        "fence.json",
        include_str!("../../../tests/fixtures/memory-vectors/fence.json"),
    ),
    (
        "hidden_characters.json",
        include_str!("../../../tests/fixtures/memory-vectors/hidden_characters.json"),
    ),
    (
        "memory_forget.json",
        include_str!("../../../tests/fixtures/memory-vectors/memory_forget.json"),
    ),
    (
        "memory_read.json",
        include_str!("../../../tests/fixtures/memory-vectors/memory_read.json"),
    ),
    (
        "memory_search.json",
        include_str!("../../../tests/fixtures/memory-vectors/memory_search.json"),
    ),
    (
        "memory_versions.json",
        include_str!("../../../tests/fixtures/memory-vectors/memory_versions.json"),
    ),
    (
        "memory_write.json",
        include_str!("../../../tests/fixtures/memory-vectors/memory_write.json"),
    ),
    (
        "ranking.json",
        include_str!("../../../tests/fixtures/memory-vectors/ranking.json"),
    ),
    (
        "summaries_block.json",
        include_str!("../../../tests/fixtures/memory-vectors/summaries_block.json"),
    ),
];

/// Cases AI6 does not pass, each with why: `(file, case, reason)`.
const DIFFERENCES: &[(&str, &str, &str)] = &[];

fn text(value: &Value, key: &str) -> String {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key}: {value}"))
        .to_owned()
}

fn optional(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().map(str::to_owned)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .map(|item| item.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn scope_of(text: &str) -> ReportScope {
    text.parse().unwrap_or_else(|why| panic!("{text}: {why}"))
}

fn seconds(ms: &Value) -> f64 {
    ms.as_i64().unwrap() as f64 / 1000.0
}

/// A memory record of the cases as a stored Report; one in `hidden` sits behind a compartment the
/// caller is not read in to.
fn report_of(memory: &Value, hidden: &BTreeSet<String>) -> Report {
    let id = text(memory, "id");
    let at = memory.get("created_ms").map_or(1.0, seconds);
    let mut report = Report::new(
        id.clone(),
        scope_of(&text(memory, "scope")),
        text(memory, "kind"),
        Severity::Info,
        text(memory, "title"),
        text(memory, "text"),
        ReportFiler::Person {
            person: "seed".to_owned(),
        },
        at,
    )
    .on_topics(strings(&memory["topics"]))
    .exposed_by(strings(&memory["exposures"]));
    report.summary = optional(memory, "summary");
    report.revision = memory.get("revision").and_then(Value::as_u64).unwrap_or(1);
    report.updated = memory.get("updated_ms").map_or(at, seconds);
    report.updated_by = optional(memory, "updated_by");
    report.state = ReportState::Standing;
    if hidden.contains(&id) {
        report.compartments = vec!["hidden".to_owned()];
    }
    report
}

fn proposal_of(proposal: &Value) -> Report {
    let mut report = Report::new(
        text(proposal, "proposal"),
        scope_of(&text(proposal, "scope")),
        text(proposal, "kind"),
        Severity::Info,
        text(proposal, "title"),
        text(proposal, "text"),
        ReportFiler::Person {
            person: "seed".to_owned(),
        },
        seconds(&proposal["created_ms"]),
    )
    .on_topics(strings(&proposal["topics"]))
    .exposed_by(strings(&proposal["exposures"]));
    report.summary = optional(proposal, "summary");
    report.updated_by = optional(proposal, "by");
    report.state = ReportState::Open;
    if let Some(target) = optional(proposal, "target") {
        report.proposes = Some(if proposal["forget"] == json!(true) {
            ReportProposes::forget(target, proposal["base"].as_u64().unwrap())
        } else {
            ReportProposes::rewrite(target, proposal["base"].as_u64().unwrap())
        });
    }
    report
}

fn memory_value(report: &Report) -> Value {
    json!({
        "id": report.id,
        "scope": report.scope.to_string(),
        "kind": report.kind,
        "title": report.title,
        "summary": report.summary,
        "topics": report.topics,
        "text": report.text,
        "revision": report.revision,
        "created_ms": memory::millis(report.created),
        "updated_ms": memory::millis(report.updated),
        "updated_by": report.updated_by,
        "exposures": report.exposures,
    })
}

fn proposal_value(report: &Report) -> Value {
    let target = report.proposes.as_ref();
    json!({
        "proposal": report.id,
        "scope": report.scope.to_string(),
        "kind": report.kind,
        "target": target.map(|target| target.target.clone()),
        "base": target.map(|target| target.revision),
        "forget": target.is_some_and(|target| target.forget),
        "title": report.title,
        "summary": report.summary,
        "topics": report.topics,
        "text": report.text,
        "exposures": report.exposures,
        "by": report.updated_by,
        "created_ms": memory::millis(report.created),
    })
}

/// The caller a case describes, and what happens around the call.
struct Vector {
    by: String,
    in_person: bool,
    reads: BTreeSet<String>,
    writes: BTreeMap<String, String>,
    allows: bool,
    exposed: Vec<String>,
    audit_fails: bool,
    kinds: Vec<String>,
    forgets: Vec<String>,
    source_bytes: u64,
    now_ms: i64,
    diff_path: String,
    ids: RefCell<VecDeque<String>>,
    proposal_ids: RefCell<VecDeque<String>>,
    seen: RefCell<Vec<String>>,
    audited: RefCell<Vec<Value>>,
    content: RefCell<Vec<Value>>,
}

impl Vector {
    fn diff_item(&self, change: &KnowledgeDiff) -> Value {
        let path = self
            .diff_path
            .replace("{scope}", &change.scope.to_string())
            .replace("{id}", &change.id);
        json!({
            "type": "diff",
            "path": path,
            "oldText": change.old_text,
            "newText": change.new_text,
        })
    }

    fn sources(&self) -> Vec<String> {
        let mut all: BTreeSet<String> = self.exposed.iter().cloned().collect();
        all.extend(self.seen.borrow().iter().cloned());
        all.into_iter().collect()
    }
}

impl ReportReader for Vector {
    fn reads_scope(&self, scope: &ReportScope) -> bool {
        self.reads.contains(&scope.to_string())
    }

    fn read_in(&self, _compartment: &str) -> bool {
        false
    }

    fn subjects(&self) -> Vec<String> {
        Vec::new()
    }
}

impl KnowledgeCaller for Vector {
    fn by(&self) -> String {
        self.by.clone()
    }

    fn filer(&self) -> ReportFiler {
        ReportFiler::Person {
            person: self.by.clone(),
        }
    }

    fn run(&self) -> Option<String> {
        None
    }

    fn writes_scope(&self, scope: &ReportScope) -> KnowledgeRight {
        match self.writes.get(&scope.to_string()).map(String::as_str) {
            Some("write") => KnowledgeRight::Write,
            Some("ask") => KnowledgeRight::Ask,
            Some("propose") => KnowledgeRight::Propose,
            _ => KnowledgeRight::Refused,
        }
    }

    fn acts_in_person(&self) -> bool {
        self.in_person
    }

    fn exposures(&self) -> Vec<String> {
        self.sources()
    }

    fn saw_marked(&self, source: &str) {
        // AI6 names the source of a marked memory it showed `report:ID`; the cases name it
        // `memory:ID`, which is the same source under the contract's default name.
        let source = source
            .strip_prefix("report:")
            .map_or_else(|| source.to_owned(), |id| format!("memory:{id}"));
        let mut seen = self.seen.borrow_mut();
        if !seen.contains(&source) {
            seen.push(source);
        }
    }

    fn mark_bytes(&self) -> Limit {
        Limit::at(self.source_bytes)
    }

    fn now(&self) -> f64 {
        self.now_ms as f64 / 1000.0
    }

    fn kinds(&self) -> Vec<String> {
        self.kinds.clone()
    }

    fn forgets(&self, kind: &str) -> bool {
        self.forgets.iter().any(|forgotten| forgotten == kind)
    }

    fn new_id(&self, proposal: bool) -> String {
        let ids = if proposal {
            &self.proposal_ids
        } else {
            &self.ids
        };
        ids.borrow_mut()
            .pop_front()
            .expect("the case names the IDs it needs")
    }

    fn ask(&self, change: Option<&KnowledgeDiff>) -> bool {
        if let Some(change) = change {
            self.content.borrow_mut().push(self.diff_item(change));
        }
        self.allows
    }

    fn show(&self, change: &KnowledgeDiff) {
        self.content.borrow_mut().push(self.diff_item(change));
    }

    fn audit(&self, action: &str, scope: &ReportScope, target: &str) -> Result<(), String> {
        if self.audit_fails {
            return Err("the log is gone".to_owned());
        }
        self.audited
            .borrow_mut()
            .push(json!([action, scope.to_string(), target]));
        Ok(())
    }
}

/// `limits` of a case as the Registry's.
fn registry_limits(limits: &Value) -> (RegistryLimits, u64) {
    let mut all = RegistryLimits::default();
    let number = |name: &str| limits.get(name).and_then(Value::as_u64);
    if let Some(bytes) = number("name_bytes") {
        all.reports.name_bytes = Limit::at(bytes);
    }
    if let Some(bytes) = number("summary_bytes") {
        all.reports.summary_bytes = Limit::at(bytes);
    }
    if let Some(bytes) = number("text_bytes") {
        all.reports.knowledge_text_bytes = Limit::at(bytes);
        all.reports.text_bytes = Limit::at(bytes);
        all.reports.record_bytes = Limit::at(
            bytes
                .saturating_mul(2)
                .max(all.reports.record_bytes.or_max() as u64),
        );
    }
    if let Some(count) = number("topics") {
        all.reports.topics = Limit::at(count);
    }
    if let Some(count) = number("scope_entries") {
        all.reports.scope_entries = Limit::at(count);
    }
    if let Some(count) = number("versions") {
        all.reports.versions = Limit::at(count);
    }
    if let Some(count) = number("proposals") {
        all.reports.proposals = Limit::at(count);
    }
    if let Some(count) = number("search_results") {
        all.reports.search_results = Limit::at(count);
    }
    if let Some(bytes) = number("query_bytes") {
        all.reports.query_bytes = Limit::at(bytes);
    }
    let source_bytes = number("source_bytes").unwrap_or(128);
    all.runs.exposure_source_bytes = Limit::at(source_bytes);
    (all, source_bytes)
}

/// The host of a case: the file's, with the case's own members laid over it.
fn host_of(file: &Value, case: &Value) -> Value {
    let mut host = file["host"].clone();
    if let Some(own) = case.get("host").and_then(Value::as_object) {
        for (key, value) in own {
            if key == "limits" {
                for (name, limit) in value.as_object().unwrap() {
                    host["limits"][name] = limit.clone();
                }
            } else {
                host[key] = value.clone();
            }
        }
    }
    host
}

/// The fenced value of a tool's answer, checked to be in the fence the host names.
fn unfenced(answer: &str, fence: &str, tool: &str) -> Result<Value, String> {
    let open = format!("<{fence} tool=\"{tool}\">\n");
    let close = format!("\n</{fence}>");
    let body = answer
        .strip_prefix(&open)
        .and_then(|rest| rest.strip_suffix(&close))
        .ok_or_else(|| format!("not fenced as {tool}: {answer}"))?;
    if body.contains('<') {
        return Err(format!("a `<` is not escaped: {answer}"));
    }
    serde_json::from_str(body).map_err(|why| format!("{why}: {answer}"))
}

/// Runs one tool case; the problems it found.
fn run_tool_case(file: &Value, case: &Value) -> Vec<String> {
    let host = host_of(file, case);
    let state = &case["state"];
    let who = &state["caller"];
    let (limits, source_bytes) = registry_limits(&host["limits"]);
    let dir = crate::controls::tests::CaseDir::new();
    // Seeded under the default limits: a case may lower one below what its own memories hold.
    let registry = FileRegistry::open(dir.path());

    let hidden: BTreeSet<String> = strings(&who["cannot_read"]).into_iter().collect();
    for memory in state["memories"].as_array().unwrap() {
        registry.file_report(&report_of(memory, &hidden)).unwrap();
    }
    for (id, versions) in state["versions"].as_object().into_iter().flatten() {
        let versions_dir = dir.path().join("report-versions").join(id);
        std::fs::create_dir_all(&versions_dir).unwrap();
        for version in versions.as_array().unwrap() {
            let report = report_of(version, &hidden);
            std::fs::write(
                versions_dir.join(format!("{}.json", report.revision)),
                serde_json::to_vec(&report).unwrap(),
            )
            .unwrap();
        }
    }
    for proposal in state["proposals"].as_array().into_iter().flatten() {
        registry.file_report(&proposal_of(proposal)).unwrap();
    }
    assert!(
        state["retired"].as_array().is_none_or(Vec::is_empty),
        "no case starts with a retired memory"
    );

    let registry = FileRegistry::builder(dir.path()).limits(limits).build();
    let aliases: BTreeMap<String, ReportScope> = who["aliases"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(alias, scope)| (alias.clone(), scope_of(scope.as_str().unwrap())))
        .collect();
    let caller = Vector {
        by: text(who, "by"),
        in_person: who["in_person"] == json!(true),
        reads: strings(&who["reads"]).into_iter().collect(),
        writes: who["writes"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(scope, right)| (scope.clone(), right.as_str().unwrap().to_owned()))
            .collect(),
        allows: who["answer"] == json!("allow"),
        exposed: strings(&who["exposed"]),
        audit_fails: who["audit_fails"] == json!(true),
        kinds: strings(&host["kinds"]),
        forgets: strings(&host["forgets"]),
        source_bytes,
        now_ms: state["now_ms"].as_i64().unwrap(),
        diff_path: text(&host, "diff_path"),
        ids: RefCell::new(strings(&state["next_ids"]).into()),
        proposal_ids: RefCell::new(strings(&state["next_proposals"]).into()),
        seen: RefCell::default(),
        audited: RefCell::default(),
        content: RefCell::default(),
    };
    let tool_host = memory::Host {
        fence: text(&host, "fence"),
        aliases,
        default_scope: scope_of(&text(who, "default_scope")),
        result_chars: Limit::UNBOUNDED,
        shipped: Vec::new(),
    };
    let settings = ReportSettings::default();
    let rules = ReportRules::new(&settings, &[]);

    let call = mcp::call_with(
        case["call"]["tool"].as_str().unwrap(),
        &case["call"]["arguments"],
    )
    .unwrap();
    let outcome = match knowledge::KnowledgeArgs::from_call(&call).expect("a memory tool") {
        Ok(input) => {
            knowledge::execute(&registry, &caller, &rules, &tool_host, false, input).outcome
        }
        Err(refused) => refused,
    };

    let mut problems = Vec::new();
    let expect = &case["expect"];
    if let Some(result) = expect.get("result") {
        let tool = case["call"]["tool"].as_str().unwrap();
        match unfenced(&outcome.text, &tool_host.fence, tool) {
            Ok(value) if !outcome.is_error && value == *result => {}
            Ok(value) => problems.push(format!("result {value}, wanted {result}")),
            Err(why) => problems.push(format!("result: {why}")),
        }
    } else {
        match serde_json::from_str::<Value>(&outcome.text) {
            Ok(value) if outcome.is_error => {
                for (key, wanted) in expect["error"].as_object().unwrap() {
                    if key != "message_example" && value.get(key) != Some(wanted) {
                        problems.push(format!("error {key}: {value}, wanted {wanted}"));
                    }
                }
            }
            _ => problems.push(format!("wanted an error, got {}", outcome.text)),
        }
    }

    let refused = outcome.is_error;
    // Read back under the default limits: a case may lower one below what its memories hold, and
    // the file Registry then does not show those memories.
    let after = state_after(&FileRegistry::open(dir.path()), &caller, state, refused);
    let before: serde_json::Map<String, Value> = state
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.as_str() != "caller")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let wanted = expect
        .get("state")
        .map_or_else(|| Value::Object(before), Value::clone);
    for (key, wanted) in wanted.as_object().unwrap() {
        if after.get(key) != Some(wanted) {
            problems.push(format!("state {key}: {}, wanted {wanted}", after[key]));
        }
    }
    let exposed = expect
        .get("caller_exposed")
        .map_or_else(|| who["exposed"].clone(), Value::clone);
    let mut wanted_sources = strings(&exposed);
    wanted_sources.sort();
    if caller.sources() != wanted_sources {
        problems.push(format!(
            "caller_exposed {:?}, wanted {wanted_sources:?}",
            caller.sources()
        ));
    }
    let content = expect
        .get("tool_call_content")
        .map_or_else(Vec::new, |items| items.as_array().unwrap().clone());
    if *caller.content.borrow() != content {
        problems.push(format!(
            "tool_call_content {:?}, wanted {content:?}",
            caller.content.borrow()
        ));
    }
    let audit = expect
        .get("audit")
        .map_or_else(Vec::new, |records| records.as_array().unwrap().clone());
    if *caller.audited.borrow() != audit {
        problems.push(format!(
            "audit {:?}, wanted {audit:?}",
            caller.audited.borrow()
        ));
    }
    problems
}

/// The state of the Registry as the cases write it.
fn state_after(
    registry: &FileRegistry,
    caller: &Vector,
    before: &Value,
    refused: bool,
) -> serde_json::Map<String, Value> {
    let known: Vec<Report> = registry
        .reports(&ReportFilter::all())
        .unwrap()
        .into_iter()
        .filter(Report::is_known)
        .collect();
    let mut memories: Vec<&Report> = known
        .iter()
        .filter(|report| report.state == ReportState::Standing)
        .collect();
    memories.sort_by(|left, right| left.id.as_bytes().cmp(right.id.as_bytes()));
    let mut retired: Vec<&Report> = known
        .iter()
        .filter(|report| {
            report.state == ReportState::Closed
                && report
                    .resolution
                    .as_ref()
                    .and_then(|resolution| resolution.outcome.as_deref())
                    == Some(RETIRED)
        })
        .collect();
    retired.sort_by(|left, right| left.id.as_bytes().cmp(right.id.as_bytes()));
    let mut proposals: Vec<&Report> = known
        .iter()
        .filter(|report| report.state == ReportState::Open)
        .collect();
    proposals.sort_by(|left, right| {
        memory::millis(left.created)
            .cmp(&memory::millis(right.created))
            .then_with(|| left.id.cmp(&right.id))
    });
    let mut versions = serde_json::Map::new();
    for report in memories.iter().chain(retired.iter()) {
        let prior = registry.report_versions(&report.id).unwrap();
        if !prior.is_empty() {
            versions.insert(
                report.id.clone(),
                Value::Array(prior.iter().map(memory_value).collect()),
            );
        }
    }
    let mut after = serde_json::Map::new();
    after.insert("now_ms".to_owned(), before["now_ms"].clone());
    let (next_ids, next_proposals) = if refused {
        (before["next_ids"].clone(), before["next_proposals"].clone())
    } else {
        (
            json!(caller.ids.borrow().iter().collect::<Vec<_>>()),
            json!(caller.proposal_ids.borrow().iter().collect::<Vec<_>>()),
        )
    };
    after.insert("next_ids".to_owned(), next_ids);
    after.insert("next_proposals".to_owned(), next_proposals);
    after.insert(
        "memories".to_owned(),
        Value::Array(memories.into_iter().map(memory_value).collect()),
    );
    after.insert("versions".to_owned(), Value::Object(versions));
    after.insert(
        "proposals".to_owned(),
        Value::Array(proposals.into_iter().map(proposal_value).collect()),
    );
    after.insert(
        "retired".to_owned(),
        Value::Array(retired.into_iter().map(memory_value).collect()),
    );
    after
}

fn pure_report(memory: &Value) -> Report {
    report_of(memory, &BTreeSet::new())
}

/// Runs one case that needs no host: words, ranking, hidden characters, the block and the fence.
fn run_pure_case(case: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(words) = case.get("words_of") {
        let got = ReportQuery::words(words.as_str().unwrap()).terms;
        if json!(got) != case["expect"] {
            problems.push(format!("words {got:?}"));
        }
    } else if let Some(query) = case.get("rank") {
        let mut asked = ReportQuery::words(query["words"].as_str().unwrap_or_default());
        if let Some(kind) = query["kind"].as_str() {
            asked = asked.of_kind(kind);
        }
        for topic in strings(&query["topics"]) {
            asked = asked.on_topic(topic);
        }
        if let Some(title) = query["title"].as_str() {
            asked = asked.titled(title);
        }
        if let Some(scope) = query["scope"].as_str() {
            asked = asked.in_scope(scope_of(scope));
        }
        let reports = case["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(pure_report)
            .collect();
        let got: Vec<String> = matching(reports, &asked)
            .into_iter()
            .map(|report| report.id)
            .collect();
        if json!(got) != case["expect"] {
            problems.push(format!("order {got:?}"));
        }
    } else if let Some(block) = case.get("block") {
        let reports: Vec<Report> = case["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(pure_report)
            .collect();
        let scopes: Vec<ReportScope> = strings(&block["scopes"])
            .iter()
            .map(|scope| scope_of(scope))
            .collect();
        let budget = block["budget"]
            .as_u64()
            .map(|bytes| usize::try_from(bytes).unwrap());
        let got = memory::starting_block(
            &reports,
            &scopes,
            block["lead"].as_str().unwrap_or_default(),
            block["fence"].as_str().unwrap(),
            budget,
        );
        let expect = &case["expect"];
        if json!(got.text) != expect["text"]
            || json!(got.shown) != expect["shown"]
            || json!(got.not_shown) != expect["not_shown"]
            || json!(got.marked_not_shown) != expect["marked_not_shown"]
        {
            problems.push(format!("block {got:?}"));
        }
        if let Some(text) = &got.text
            && json!(text.len()) != expect["bytes"]
        {
            problems.push(format!("bytes {}", text.len()));
        }
    } else if let Some(arguments) = case.get("hidden") {
        let mut fields: Vec<(String, &str)> = Vec::new();
        for key in ["id", "scope", "kind", "title", "summary"] {
            if let Some(text) = arguments[key].as_str() {
                fields.push((format!("input.{key}"), text));
            }
        }
        for (index, topic) in arguments["topics"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(topic) = topic.as_str() {
                fields.push((format!("input.topics[{index}]"), topic));
            }
        }
        if let Some(text) = arguments["text"].as_str() {
            fields.push(("input.text".to_owned(), text));
        }
        let got = memory::hidden_in(fields);
        match (&case["expect"], got) {
            (Value::Null, None) => {}
            (wanted, Some((at, code_point))) if wanted.is_object() => {
                let refusal: Value =
                    serde_json::from_str(&memory::hidden_character(&at, &code_point).text).unwrap();
                for (key, value) in wanted.as_object().unwrap() {
                    if refusal.get(key) != Some(value) {
                        problems.push(format!("hidden {key}: {refusal}"));
                    }
                }
            }
            (wanted, got) => problems.push(format!("hidden {got:?}, wanted {wanted}")),
        }
    } else if let Some(fenced) = case.get("fence") {
        let chars = fenced["result_chars"]
            .as_u64()
            .map_or(Limit::UNBOUNDED, Limit::at);
        let got = memory::fence(
            fenced["name"].as_str().unwrap(),
            fenced["tool"].as_str().unwrap(),
            &fenced["value"],
            chars,
        );
        if json!(got) != case["expect"] {
            problems.push(format!("fence {got:?}"));
        }
    } else {
        problems.push("unknown case shape".to_owned());
    }
    problems
}

#[test]
fn the_shared_memory_vectors_run_against_ai6s_tools() {
    let (mut run, mut failed, mut listed_failing) = (0, Vec::new(), 0);
    for (file_name, source) in FILES {
        let file: Value = serde_json::from_str(source).unwrap();
        for case in file["cases"].as_array().unwrap() {
            let name = text(case, "name");
            run += 1;
            let problems = if case.get("call").is_some() {
                run_tool_case(&file, case)
            } else {
                run_pure_case(case)
            };
            let listed = DIFFERENCES.iter().any(|(listed_file, listed_name, _)| {
                *listed_file == file_name && *listed_name == name
            });
            match (problems.is_empty(), listed) {
                (true, false) => {}
                (false, true) => listed_failing += 1,
                (true, true) => failed.push(format!(
                    "{file_name} {name}: passes now, drop it from DIFFERENCES"
                )),
                (false, false) => {
                    failed.push(format!("{file_name} {name}: {}", problems.join("; ")))
                }
            }
        }
    }
    println!(
        "memory vectors: {} of {run} pass, {listed_failing} differ on purpose",
        run - failed.len() - listed_failing
    );
    assert_eq!(run, 200);
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
