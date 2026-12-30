// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The providers of Bohío's source kinds, which the node made for a Theater serves
//! (`access = { sources = { … } }`): loaded once for the process, and lent to each node.
//!
//! They have a registry of their own, since one of them may have the ID of a provider of AI6's kinds: `ssh` is both.

use std::collections::BTreeSet;

use bohio::access::Sources;
use bohio_api::{DesktopSource, ExecSource, FilesSource, MediaSource, PowerSource, TerminalSource};
use guatiao::library::kind::{LibraryParts, ProviderParts};
use guatiao::library::{Declared, Kind, KindTable, ProviderView, Registry};

/// Bohío's source kinds, by the names the kinds themselves have.
const KINDS: [&str; 6] = [
    <dyn TerminalSource as Kind>::NAME,
    <dyn ExecSource as Kind>::NAME,
    <dyn FilesSource as Kind>::NAME,
    <dyn DesktopSource as Kind>::NAME,
    <dyn PowerSource as Kind>::NAME,
    <dyn MediaSource as Kind>::NAME,
];

/// Whether a library serves one of Bohío's source kinds.
pub(super) fn declares_one(declared: &Declared) -> bool {
    declared.kinds().any(|kind| KINDS.contains(&kind))
}

/// The filter of the scan for these libraries.
pub(super) fn declares_kind(declared: &Declared) -> Result<(), String> {
    if declares_one(declared) {
        Ok(())
    } else {
        Err("it declares no Bohio source kind".to_owned())
    }
}

/// The providers of `registry` named in `wanted`, as sources a node can be made from. Each is the one already loaded:
/// its tables and what they point into stay for as long as the node does.
pub(super) fn lend(registry: &Registry, wanted: &BTreeSet<String>) -> Result<Lent, String> {
    let mut lent = Vec::new();
    for id in wanted {
        let provider = registry.providers_of(id).next().ok_or_else(|| {
            let known: BTreeSet<&str> = registry.all().iter().map(|known| known.id()).collect();
            format!(
                "provider {id:?} is not loaded (of Bohio's sources, this Station has: {})",
                known.into_iter().collect::<Vec<_>>().join(", ")
            )
        })?;
        lent.push((provider.version().to_owned(), provider.view().clone()));
    }
    Ok(Lent(lent))
}

/// Providers of this process, each with its version, to be lent to a node.
pub(super) struct Lent(Vec<(String, ProviderView)>);

impl Lent {
    /// The sources of one node: none of the names yet, and these providers to build them from.
    pub(super) fn sources(&self) -> Result<Sources, String> {
        let sources = Sources::unconfigured();
        for (version, view) in &self.0 {
            view.available()
                .map_err(|why| format!("provider {:?} is unavailable: {why}", view.id()))?;
            sources
                .register_library(&format!("ai6-lent-{}", view.id()), |_| {
                    Some(parts(version, view))
                })
                .map_err(|why| format!("provider {:?} cannot be used: {why}", view.id()))?;
        }
        Ok(sources)
    }
}

/// `view` described again, for another registry of this process.
fn parts(version: &str, view: &ProviderView) -> LibraryParts {
    let mut provider = ProviderParts::builder(view.id())
        .name(view.display_name())
        .version(version)
        .ctx(view.ctx())
        .keep(view.clone());
    for kind in view.kinds() {
        provider = match view.table_for(kind) {
            Some((table, size)) => provider.table(KindTable::new(kind, table, size)),
            None => provider.kinds(&[kind]),
        };
    }
    if let Some(schema) = view.config() {
        provider = provider.config(schema.clone());
    }
    if let Some(meta) = view.meta() {
        provider = provider.meta(meta.clone());
    }
    if let Some(create) = view.create() {
        provider = provider.create(create);
    }
    if let Some(destroy) = view.destroy() {
        provider = provider.destroy(destroy);
    }
    if let Some(document) = view.kind_descriptions() {
        provider = provider.kind_descriptions(document.to_owned());
    }
    LibraryParts::new(
        &format!("ai6-lent-{}", view.id()),
        version,
        vec![provider.build()],
    )
}
