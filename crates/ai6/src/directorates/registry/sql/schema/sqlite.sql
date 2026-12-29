-- AI6 Registry and roster, SQLite schema version 6: the families whose
-- records are text. Those that moved to columns are declared beside their stores
-- (`coqui_db::records::Table`, ai6_rec_*) and made after these.
--
-- Records are JSON text in the same shape the file Registry writes, with the columns a
-- lookup needs beside them. Every row carries the revision of the write that last touched
-- it: the value of its clock row in ai6_clock, which each write transaction advances first.
--
-- Opening a database runs the statements for what it lacks, so each one can be run again: a new
-- table or index goes here and needs no script, and the version stays. A new column goes in its
-- table here; a table that lacks a column its schema gives it is refused by name. What moves
-- data needs a script.

CREATE TABLE IF NOT EXISTS ai6_schema (version INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS ai6_clock (
    name TEXT PRIMARY KEY,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_stations (
    station TEXT PRIMARY KEY,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_station_settings (
    station TEXT PRIMARY KEY,
    max_concurrent_missions INTEGER NOT NULL,
    min_free_memory_mb INTEGER NOT NULL,
    max_cpu_percent INTEGER NOT NULL,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_agent_roles (
    operation TEXT NOT NULL,
    id TEXT NOT NULL,
    role TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (operation, id)
);

CREATE TABLE IF NOT EXISTS ai6_agent_records (
    agent TEXT PRIMARY KEY,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Values sealed to named Stations: ciphertext and who may open it, never a key or a value.
CREATE TABLE IF NOT EXISTS ai6_sealed_values (
    name TEXT PRIMARY KEY,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Each Station's public sealing key, signed by its identity.
CREATE TABLE IF NOT EXISTS ai6_sealing_keys (
    station TEXT PRIMARY KEY,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- The configuration provider: one table per record family. scope is '' for a global
-- record or station:<id> for one Station's; definition is a JSON object with the keys of the
-- record's table in its family file. A singleton family's one record is keyed 'settings'.

CREATE TABLE IF NOT EXISTS ai6_config_operation (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_agent (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_role (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_fragment (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_assistant (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_cover (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_theater (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_loadout (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_sandbox (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_mcp (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_overlay (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_secret (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_secret_provider (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_pool (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_cables (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_plugin (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_station (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_tls (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_access (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_operation_access (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_unex (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_roster (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_compartment (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_review (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_charge (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_registry (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

CREATE TABLE IF NOT EXISTS ai6_config_cache (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

-- The policies the application is judged against: the one root record.
CREATE TABLE IF NOT EXISTS ai6_config_policies (
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    definition TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (scope, key)
);

-- The last definitions of each configuration record, newest by revision: what a record was before
-- a change replaced it. revision is the clock's at the write (0: held before versions were kept),
-- written_at Unix seconds (0: unknown), person who wrote it. definition is the record's JSON as
-- a read of it shows it, a credential as <redacted>.
CREATE TABLE IF NOT EXISTS ai6_config_history (
    record TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    revision INTEGER NOT NULL,
    written_at REAL NOT NULL,
    person TEXT NOT NULL DEFAULT '',
    definition TEXT NOT NULL,
    PRIMARY KEY (record, scope, key, revision)
);

-- Where a stored record sends credentials, one digest per place, as a person with the right to the
-- secrets last saved it. A record none of whose places is here was stored before that was asked.
CREATE TABLE IF NOT EXISTS ai6_config_destinations (
    record TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT '',
    key TEXT NOT NULL,
    digest TEXT NOT NULL,
    PRIMARY KEY (record, scope, key, digest)
);

-- A Mission's reviews, one JSON record per gate, written over the revision it read.
CREATE TABLE IF NOT EXISTS ai6_mission_reviews (
    mission_id TEXT NOT NULL,
    gate TEXT NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (mission_id, gate)
);

-- The issues a Mission is linked to, as one JSON list per Mission.
CREATE TABLE IF NOT EXISTS ai6_mission_issues (
    mission_id TEXT PRIMARY KEY,
    links TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Every write to a tracker: state is pending, held, sending, posted, refused or failed.
CREATE TABLE IF NOT EXISTS ai6_issue_outbox (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai6_issue_outbox_state ON ai6_issue_outbox (state);

-- The questions Agents asked on linked issues, one JSON list per Mission.
CREATE TABLE IF NOT EXISTS ai6_issue_questions (
    mission_id TEXT PRIMARY KEY,
    questions TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Comments from permitted authors of linked issues, one JSON list per Mission.
CREATE TABLE IF NOT EXISTS ai6_issue_replies (
    mission_id TEXT PRIMARY KEY,
    replies TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Where the last poll of an instance's replies stopped.
CREATE TABLE IF NOT EXISTS ai6_issue_cursors (
    operation TEXT NOT NULL,
    tracker TEXT NOT NULL,
    cursor TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (operation, tracker)
);

-- Agents' proposals to create issues: state is pending, approved, rejected or created.
CREATE TABLE IF NOT EXISTS ai6_issue_proposals (
    id TEXT PRIMARY KEY,
    mission_id TEXT NOT NULL,
    state TEXT NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_oo_preferences (
    person TEXT PRIMARY KEY NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_agent_links (
    link_id TEXT PRIMARY KEY NOT NULL,
    person TEXT NOT NULL,
    peer TEXT NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai6_agent_links_person ON ai6_agent_links (person);
CREATE INDEX IF NOT EXISTS ai6_agent_links_peer ON ai6_agent_links (peer);

CREATE TABLE IF NOT EXISTS ai6_agent_link_codes (
    digest TEXT PRIMARY KEY NOT NULL,
    person TEXT NOT NULL,
    expires REAL NOT NULL,
    revision INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai6_trial_suites (
    operation TEXT NOT NULL,
    id TEXT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (operation, id)
);

CREATE TABLE IF NOT EXISTS ai6_principals (
    id TEXT PRIMARY KEY,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);

-- Sign-in factor documents (pending sign-ins, one-time code accounts and enrolments) by
-- family and key; the text is the family owner's.
CREATE TABLE IF NOT EXISTS ai6_factors (
    family TEXT NOT NULL,
    doc_key TEXT NOT NULL,
    text TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (family, doc_key)
);
-- What a gateway reads to see which documents of a family changed since the revision it saw.
CREATE INDEX IF NOT EXISTS ai6_factors_revision ON ai6_factors (family, revision);

-- Mail between the gateways sharing this Registry: a row waits for the one taker who deletes
-- it. A gateway asks for the rows newer than the revision it saw.
CREATE TABLE IF NOT EXISTS ai6_gateway_mail (
    mail_id TEXT PRIMARY KEY,
    addressee TEXT NOT NULL,
    kind TEXT NOT NULL,
    body TEXT NOT NULL,
    expires REAL NOT NULL,
    revision INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai6_gateway_mail_revision ON ai6_gateway_mail (revision);
CREATE INDEX IF NOT EXISTS ai6_gateway_mail_addressee ON ai6_gateway_mail (addressee, revision);
CREATE INDEX IF NOT EXISTS ai6_gateway_mail_expires ON ai6_gateway_mail (expires);

-- Frames of a stream that a gateway ingests and another gateway watches, kept to a bound.
CREATE TABLE IF NOT EXISTS ai6_gateway_frames (
    stream TEXT NOT NULL,
    seq INTEGER NOT NULL,
    frame BLOB NOT NULL,
    at REAL NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (stream, seq)
);
CREATE INDEX IF NOT EXISTS ai6_gateway_frames_revision ON ai6_gateway_frames (stream, revision);
CREATE INDEX IF NOT EXISTS ai6_gateway_frames_at ON ai6_gateway_frames (at);

CREATE TABLE IF NOT EXISTS ai6_controls (
    control_id TEXT NOT NULL PRIMARY KEY,
    station TEXT NOT NULL,
    status TEXT NOT NULL,
    record TEXT NOT NULL,
    revision INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS ai6_controls_revision ON ai6_controls (revision);
CREATE INDEX IF NOT EXISTS ai6_controls_station ON ai6_controls (station, status);
