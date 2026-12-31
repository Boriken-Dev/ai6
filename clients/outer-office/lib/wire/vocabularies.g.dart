// Generated from crates/ai6/src/wire/vocabularies.rs; a test there fails when it differs.
// To write it: cargo run -p ai6 --features cli --example settings_reference
// dart format off

/// The word lists of the version the app was built with, one enum schema for each.
const bundledVocabulariesJson = r'''
{
  "type": "object",
  "properties": {
    "actions": {
      "type": "string",
      "enum": [
        "access.manage",
        "access.read",
        "account.manage",
        "agent.configure",
        "agent.read",
        "approval.class",
        "approval.decide",
        "assistant.external",
        "assistant.memory.admin",
        "assistant.own_agent",
        "audit.read",
        "cable.read",
        "cable.send",
        "charge.converse",
        "compartment.cover",
        "compartment.manage",
        "compartment.read",
        "config.manage",
        "config.read",
        "issue.comment",
        "issue.create",
        "issue.link",
        "issue.update",
        "memory.write",
        "mission.control",
        "mission.create",
        "mission.delete",
        "mission.read",
        "mission.review",
        "mission.status",
        "mission.verify",
        "plugin.manage",
        "pool.manage",
        "pool.read",
        "product.read",
        "roster.manage",
        "roster.read",
        "run.context",
        "run.delete",
        "run.input",
        "run.read",
        "secret.provide",
        "secret.reveal",
        "station.configure",
        "station.enroll",
        "station.host",
        "station.host.grant",
        "station.read"
      ],
      "description": "Every action an access role can hold."
    },
    "operation_actions": {
      "type": "string",
      "enum": [
        "access.manage",
        "access.read",
        "agent.configure",
        "agent.read",
        "approval.class",
        "approval.decide",
        "audit.read",
        "cable.read",
        "cable.send",
        "charge.converse",
        "compartment.cover",
        "issue.comment",
        "issue.create",
        "issue.link",
        "issue.update",
        "memory.write",
        "mission.control",
        "mission.create",
        "mission.delete",
        "mission.read",
        "mission.review",
        "mission.status",
        "mission.verify",
        "pool.manage",
        "pool.read",
        "product.read",
        "run.context",
        "run.delete",
        "run.input",
        "run.read",
        "secret.provide",
        "secret.reveal"
      ],
      "description": "The actions that mean something on an Operation: what a role bound there can hold."
    },
    "station_actions": {
      "type": "string",
      "enum": [
        "approval.decide",
        "audit.read",
        "charge.converse",
        "station.configure",
        "station.enroll",
        "station.host",
        "station.host.grant",
        "station.read"
      ],
      "description": "The actions that mean something on a Station."
    },
    "board_states": {
      "type": "string",
      "enum": [
        "queued",
        "working",
        "blocked",
        "stalled",
        "parked",
        "quarantined",
        "held",
        "verifying",
        "done",
        "failed",
        "abandoned"
      ],
      "description": "The states of a Mission or Run on the board, in the board's order."
    },
    "mission_states": {
      "type": "string",
      "enum": [
        "queued",
        "working",
        "blocked",
        "stalled",
        "done",
        "failed",
        "blown",
        "abandoned",
        "parked",
        "quarantined",
        "held",
        "verifying"
      ],
      "description": "Every state a Mission can be in."
    },
    "ended_states": {
      "type": "string",
      "enum": [
        "done",
        "failed",
        "blown",
        "abandoned"
      ],
      "description": "The states in which a Mission is over."
    },
    "live_states": {
      "type": "string",
      "enum": [
        "working",
        "blocked",
        "stalled"
      ],
      "description": "The states in which a Mission may have a live Run to attach to."
    },
    "attention_states": {
      "type": "string",
      "enum": [
        "blocked",
        "stalled",
        "quarantined",
        "held",
        "verifying"
      ],
      "description": "The states in which a Mission has not ended and is for a person to look at."
    },
    "retry_states": {
      "type": "string",
      "enum": [
        "stalled",
        "done",
        "failed",
        "blown",
        "abandoned"
      ],
      "description": "The states from which a retry queues a Mission's next Run."
    },
    "resume_states": {
      "type": "string",
      "enum": [
        "blocked",
        "stalled",
        "parked"
      ],
      "description": "The states in which a Mission's Run can be resumed."
    },
    "interrupt_states": {
      "type": "string",
      "enum": [
        "working"
      ],
      "description": "The states in which a Mission's Run can be interrupted."
    },
    "verdict_states": {
      "type": "string",
      "enum": [
        "done",
        "held",
        "verifying"
      ],
      "description": "The states of a Run with an outcome to check and to give a verdict on."
    },
    "open_brief_states": {
      "type": "string",
      "enum": [
        "new",
        "held",
        "claimed"
      ],
      "description": "The states of a filed brief whose work has not ended."
    },
    "brief_states": {
      "type": "string",
      "enum": [
        "new",
        "held",
        "claimed",
        "done",
        "failed"
      ],
      "x-enum-labels": {
        "new": "Queued",
        "held": "Held",
        "claimed": "Claimed",
        "done": "Done",
        "failed": "Failed"
      },
      "description": "The states of a filed brief, which the search of Missions takes."
    },
    "scorecard_judgments": {
      "type": "string",
      "enum": [
        "done",
        "failed",
        "blown",
        "stalled",
        "disputed",
        "waiting_on_person",
        "budget_stop",
        "parked",
        "lost",
        "handed_off",
        "withdrawn",
        "running",
        "unrecorded"
      ],
      "x-enum-labels": {
        "waiting_on_person": "waiting on person",
        "budget_stop": "budget stops",
        "parked": "parked by a limit",
        "lost": "lost with a Station",
        "handed_off": "handed to another",
        "withdrawn": "withdrawn by a person",
        "unrecorded": "no outcome recorded"
      },
      "description": "What a scorecard says a run came to, in the order it lists them."
    },
    "account_kinds": {
      "type": "string",
      "enum": [
        "claude-oauth-token",
        "codex-access-token",
        "config-dir",
        "harness-login"
      ],
      "description": "The kinds of account a harness keeps itself, which take no provider and no settings."
    },
    "report_states": {
      "type": "string",
      "enum": [
        "open",
        "assessed",
        "closed",
        "standing"
      ],
      "x-enum-labels": {
        "open": "Open",
        "assessed": "Assessed",
        "closed": "Closed",
        "standing": "Standing"
      },
      "description": "Where a Report stands, in the order it moves through them."
    },
    "report_likelihoods": {
      "type": "string",
      "enum": [
        "remote_chance",
        "highly_unlikely",
        "unlikely",
        "realistic_possibility",
        "likely",
        "highly_likely",
        "almost_certain"
      ],
      "x-enum-labels": {
        "remote_chance": "remote chance (under 5%)",
        "highly_unlikely": "highly unlikely (10-20%)",
        "unlikely": "unlikely (25-35%)",
        "realistic_possibility": "realistic possibility (40-50%)",
        "likely": "likely (55-75%)",
        "highly_likely": "highly likely (80-90%)",
        "almost_certain": "almost certain (over 95%)"
      },
      "description": "The probability yardstick, least to most likely, each with its band."
    },
    "report_confidences": {
      "type": "string",
      "enum": [
        "high",
        "moderate",
        "low"
      ],
      "description": "How sure an assessor is of its own judgement."
    },
    "report_verdicts": {
      "type": "string",
      "enum": [
        "mission",
        "duplicate",
        "related",
        "no_action",
        "awaiting",
        "later",
        "decision",
        "accepted"
      ],
      "x-enum-labels": {
        "mission": "Mission",
        "duplicate": "Duplicate",
        "related": "Related",
        "no_action": "No action",
        "awaiting": "Awaiting an answer",
        "later": "Later",
        "decision": "Decision",
        "accepted": "Accepted"
      },
      "description": "What a Report can be assessed as."
    },
    "report_outcomes": {
      "type": "string",
      "enum": [
        "mission_done",
        "mission_failed",
        "decision_approved",
        "decision_rejected",
        "duplicate",
        "related",
        "no_action",
        "accepted",
        "retired"
      ],
      "x-enum-labels": {
        "mission_done": "Mission done",
        "mission_failed": "Mission failed",
        "decision_approved": "Decision approved",
        "decision_rejected": "Decision rejected",
        "duplicate": "Duplicate",
        "related": "Related",
        "no_action": "No action",
        "accepted": "Accepted",
        "retired": "Retired"
      },
      "description": "How a Report closes."
    },
    "report_kinds": {
      "type": "string",
      "enum": [
        "memory",
        "tradecraft",
        "rule",
        "contact"
      ],
      "x-enum-labels": {
        "memory": "Memory",
        "tradecraft": "Tradecraft",
        "rule": "Rule",
        "contact": "Contact"
      },
      "description": "The kinds of Report that hold what AI6 knows."
    },
    "station_repair_verbs": {
      "type": "string",
      "enum": [
        "restart",
        "config-check",
        "rollback",
        "install"
      ],
      "description": "What a person can ask of a Station's host, in order."
    },
    "report_filers": {
      "type": "string",
      "enum": [
        "source",
        "agent",
        "charge",
        "person",
        "assistant",
        "outside",
        "probe",
        "review",
        "watchdog",
        "built_in"
      ],
      "x-enum-labels": {
        "source": "A Source",
        "agent": "An Agent",
        "charge": "A charge",
        "person": "A person",
        "assistant": "Moneypenny",
        "outside": "An outside assistant",
        "probe": "A probe",
        "review": "A review",
        "watchdog": "The Watchdog",
        "built_in": "This build"
      },
      "description": "Who or what can file a Report."
    },
    "clearances": {
      "type": "string",
      "enum": [
        "desk",
        "field",
        "00"
      ],
      "x-enum-labels": {
        "desk": "Desk: reads and reports",
        "field": "Field: does the work",
        "00": "00: acts unattended where the Operation allows"
      },
      "description": "How far an Agent may act, lowest first."
    },
    "record_kinds": {
      "type": "string",
      "enum": [
        "operations",
        "agents",
        "roles",
        "fragments",
        "covers",
        "reviews",
        "assistant",
        "roster",
        "station",
        "plugins",
        "tls",
        "cables",
        "unex",
        "charges",
        "registry",
        "cache",
        "theaters",
        "loadouts",
        "sandboxes",
        "mcps",
        "overlays",
        "secrets",
        "secret_providers",
        "pools",
        "policies"
      ],
      "x-enum-labels": {
        "operations": "Operation",
        "agents": "Agent",
        "roles": "Role",
        "fragments": "Policy text",
        "covers": "Cover policy",
        "reviews": "Review policy",
        "assistant": "Moneypenny's settings",
        "roster": "Roster settings",
        "station": "Station settings",
        "plugins": "Provider library",
        "tls": "TLS policy",
        "cables": "Cable relay",
        "unex": "Universal Exports settings",
        "charges": "Charge",
        "registry": "Registry limits",
        "cache": "Prompt cache lifetimes",
        "theaters": "Theater",
        "loadouts": "Loadout",
        "sandboxes": "Sandbox profile",
        "mcps": "MCP server",
        "overlays": "Overlay",
        "secrets": "Secret",
        "secret_providers": "Secret provider",
        "pools": "Account pool",
        "policies": "Settings policies"
      },
      "description": "The kinds of configuration record the record routes serve, and what one is called."
    },
    "station_record_kinds": {
      "type": "string",
      "enum": [
        "station",
        "plugins",
        "tls",
        "cables",
        "cache",
        "theaters",
        "loadouts",
        "sandboxes",
        "mcps",
        "overlays",
        "secrets",
        "secret_providers",
        "pools"
      ],
      "description": "The kinds of record a Station may have of its own."
    },
    "config_record_kinds": {
      "type": "string",
      "enum": [
        "station",
        "plugins",
        "tls",
        "cables",
        "unex",
        "charges",
        "registry",
        "cache",
        "theaters",
        "loadouts",
        "sandboxes",
        "mcps",
        "overlays",
        "secrets",
        "secret_providers",
        "pools",
        "policies"
      ],
      "description": "The kinds of record whose rights are config.read and config.manage on their family."
    },
    "record_tables": {
      "type": "string",
      "enum": [
        "operations",
        "agents",
        "roles",
        "fragments",
        "covers",
        "reviews",
        "assistant",
        "roster",
        "station",
        "plugins",
        "tls",
        "cables",
        "unex",
        "charges",
        "registry",
        "cache",
        "theaters",
        "loadouts",
        "sandboxes",
        "mcps",
        "overlays",
        "secrets",
        "secret_providers",
        "pools",
        "policies",
        "compartments"
      ],
      "x-enum-labels": {
        "operations": "operation",
        "agents": "agent",
        "roles": "role",
        "fragments": "fragment",
        "covers": "cover",
        "reviews": "review",
        "plugins": "plugin",
        "charges": "charge",
        "theaters": "theater",
        "loadouts": "loadout",
        "sandboxes": "sandbox",
        "mcps": "mcp",
        "overlays": "overlay",
        "secrets": "secret",
        "secret_providers": "secret_provider",
        "pools": "pool",
        "compartments": "compartment"
      },
      "description": "The kinds of record, each with the table a configuration file holds it in."
    },
    "read_in_subjects": {
      "type": "string",
      "enum": [
        "operation",
        "mission",
        "agent",
        "group",
        "person",
        "account"
      ],
      "x-enum-labels": {
        "operation": "An Operation",
        "mission": "A Mission",
        "agent": "An Agent",
        "group": "A group of people",
        "person": "A person",
        "account": "An account"
      },
      "description": "Who or what a compartment reads in."
    }
  }
}
''';
