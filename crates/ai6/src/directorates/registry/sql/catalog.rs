//! The catalog of a fresh database: every table with its columns, every index and view, as
//! SQLite and PostgreSQL report them. `schema/<dialect>.catalog.txt` holds what a build makes;
//! a database a production Station already runs must open with this build unchanged, so the
//! catalog changes only with a deliberate change to the schema files.
//!
//! `AI6_WRITE_SQL_CATALOG=1` writes the files instead of comparing.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use super::SqlRegistry;
use crate::directorates::registry::suite;

const WRITE_ENV: &str = "AI6_WRITE_SQL_CATALOG";

/// The catalog file of `dialect`.
fn file(dialect: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/directorates/registry/sql/schema")
        .join(format!("{dialect}.catalog.txt"))
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Each row of `sql` as `{prefix} {columns joined}`, sorted.
fn lines(
    registry: &SqlRegistry,
    sql: &str,
    prefix: &str,
    columns: usize,
) -> io::Result<BTreeSet<String>> {
    registry.db.read(|tx| {
        tx.query(sql, &[])?
            .into_iter()
            .map(|row| {
                let mut line = prefix.to_owned();
                for index in 0..columns {
                    line.push(' ');
                    line.push_str(&squeeze(&row.text(index)?));
                }
                Ok(line)
            })
            .collect()
    })
}

/// The catalog of the database `registry` is open on, one sorted line for each column, index
/// and view.
fn catalog(registry: &SqlRegistry) -> String {
    let (columns, width, indexes, views) = match registry.db.dialect() {
        #[cfg(feature = "sqlite")]
        super::db::Dialect::Sqlite => (
            "SELECT m.name, c.name, c.type, CAST(c.\"notnull\" AS TEXT), \
             CAST(c.pk AS TEXT), COALESCE(c.dflt_value, '') \
             FROM sqlite_master m, pragma_table_xinfo(m.name) c \
             WHERE m.type = 'table' AND c.hidden <> 1",
            6,
            "SELECT name, tbl_name, COALESCE(sql, '') FROM sqlite_master WHERE type = 'index'",
            "SELECT name, COALESCE(sql, '') FROM sqlite_master WHERE type = 'view'",
        ),
        #[cfg(feature = "postgres")]
        super::db::Dialect::Postgres => (
            "SELECT table_name::text, column_name::text, data_type::text, is_nullable::text, \
             COALESCE(column_default::text, '') \
             FROM information_schema.columns WHERE table_schema = current_schema()",
            5,
            "SELECT indexname::text, tablename::text, \
             replace(indexdef, current_schema()::text || '.', '') \
             FROM pg_indexes WHERE schemaname = current_schema()",
            "SELECT viewname::text, replace(definition, current_schema()::text || '.', '') \
             FROM pg_views WHERE schemaname = current_schema()",
        ),
    };
    let mut text = String::new();
    for (heading, found) in [
        ("columns", lines(registry, columns, "column", width)),
        ("indexes", lines(registry, indexes, "index", 3)),
        ("views", lines(registry, views, "view", 2)),
    ] {
        text.push_str(&format!("# {heading}\n"));
        for line in found.unwrap() {
            text.push_str(&line);
            text.push('\n');
        }
    }
    text
}

fn check(dialect: &str, registry: &SqlRegistry) {
    let made = catalog(registry);
    let path = file(dialect);
    if std::env::var(WRITE_ENV).is_ok_and(|value| value == "1") {
        std::fs::write(&path, &made).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}; write it with {WRITE_ENV}=1", path.display()))
        .replace("\r\n", "\n");
    assert!(
        made == kept,
        "the {dialect} catalog differs from {}:\n{}",
        path.display(),
        differences(&kept, &made)
    );
}

/// The lines only one side has, `-` for the file's and `+` for the database's.
fn differences(kept: &str, made: &str) -> String {
    let (kept, made): (BTreeSet<&str>, BTreeSet<&str>) =
        (kept.lines().collect(), made.lines().collect());
    kept.difference(&made)
        .map(|line| format!("- {line}"))
        .chain(made.difference(&kept).map(|line| format!("+ {line}")))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_catalog_of_a_fresh_database_matches_its_snapshot() {
    #[cfg(feature = "sqlite")]
    {
        let store = suite::SqliteStore::new();
        check("sqlite", &SqlRegistry::open(&store.location()).unwrap());
    }
    #[cfg(feature = "postgres")]
    match suite::PostgresStore::new() {
        Some(store) => check("postgres", &SqlRegistry::open(&store.location()).unwrap()),
        None => eprintln!(
            "skipped the PostgreSQL catalog: {}",
            suite::POSTGRES_URL_ENV
        ),
    }
}
