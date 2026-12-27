# AOS conformance vectors

JSON data an implementation in any language tests against. The format of each file, the comparison
rules and the classes they serve are in
[Conformance](https://boriken-dev.github.io/agent-overlay-spec/spec/v0/conformance/#vectors).

| File | What it checks |
| --- | --- |
| `reading.json` | Format line, TOML default, JSON and YAML data model, static reading, limits, `dotenv` and its substitution, env-script output, and catalogs read by file name |
| `front_matter.json` | `OVERLAY.md` and front matter: the split, the closing fence, a byte-order mark and `\r`, the body's bytes, positions, bounds, the format line, restricted YAML including billion-laughs and deep-nesting shapes, a context file's text, and an overlay's two manifests and its context |
| `skills.json` | Skills from elsewhere: where a name resolves, missing and ambiguous names, pins, what a consumer that does not fetch says, collisions, and the checks on a fetched skill, with the files its digest covers |
| `validation.json` | Every field, valid and invalid, and files a field names; whether a manifest with problems under `about` still applies; which skill names a validator flags |
| `names.json` | Overlay identities, normalization, root variables |
| `source.json` | `[git+]<location>[@<ref>][#<path>]` |
| `digest.json` | The tree digest |
| `archive.json` | An overlay read from an archive: its digest from the entries in any order, links (hard links included), an entry named twice, names that normalize to another or leave the root, and names a zip or tar holds twice and differently |
| `requirements.json` | The lines of a Python dependency file, accepted or refused before pip reads them: options, URLs, paths, variables, a lock's pins and hashes, and comments that end where pip ends them |
| `servers.json` | The environment a stdio MCP server starts with: what the text of its `env` reads (its overlay's values, an earlier and a later overlay's, roots, no sibling entry, no secret), paths, references, `env_passthrough` |
| `commands.json` | The commands `scripts` exposes: interpreters by extension, the OS, `false`, an entry over a discovered command, collisions, a missing interpreter |
| `harness.json` | A harness's hints and their defaults, and the keys of its table that are kept and never applied |
| `compose.json` | `requires`, cycles, composition order, contributions, environment across overlays (values chained from one overlay to the next, and `pre-env` hooks' output before every overlay's), and the defaults of `rules`, `context`, `skills` and `paths` |
| `effective.json` | One overlay's environment, setup, setup phases, runtime, needs and non-default settings on a given OS, with the defaults of `paths`, `env_files`, `env_scripts` and `setup`, and env scripts off until the digest is allowed |
| `templating.json` | `${NAME}` in context and in a bundled skill's body: the five `AOS_` names, an unknown name and other forms left as written, `$${`, options with a default, with a configured value and with the wrong type, a sensitive option kept out, and a value never read again |
| `catalog.json` | Catalogs in both forms, overlays and skills, sources resolved beside the catalog, refused entries and ignored fields, names several catalogs share, and icons |
| `knowledge.json` | Knowledge served through MCP: the tools and their input schemas, argument validation, `kb_list` and `kb_read` over trees (what is knowledge, paths and links, lines, size bounds, written-out text, the overlay limit), the expanded default (`${...}`, `@path` includes: nesting, a depth, cycles, what is no include, code, the folder it is resolved from, an included file's own format, lines counted in the served text), markdown and raw as written, the extensions that read a first line, the real envsubst (GNU's defaults, each dialect's core, `pattern`, `features`, `undefined`) and Mustache (escaping and `escape=none`, delimiters, partials inside the overlay, standalone lines), templates (the aos and agentic names, `envsubst` and `mustache` with the facts, the caller's environment and context, the forms of the first line, an engine this server does not have and the context front matter it gets, refusals), the MCP result, and the hint |
| `knowledge_search.json` | The rules a `kb_search` answer follows: the entry per overlay, the declared mode, `top`, the path limit, the passage and its lines and text, written-out text, and the order of passages |
| `context.json` | A project's context files: the order of a directory (places, local files, patterns, byte order), the walk from the root to the working directory, `AGENTS_DIR` and `AGENTS_CONTEXT` with their separators, defaults and invalid entries, what a harness that loads a path itself leaves out, and what a change of directory feeds |
| `hooks.json` | Hooks: which run at each event and with what, `hook.<ext>` chosen by runtime, off until allowed at one digest (a project's over every file beside its configuration), a guard that is off keeping its overlay inactive, events a consumer cannot fire or fires in part; each event's payload; which calls a `match` selects; a run's output, and every way it fails, an attempt to grant, an undeclared variable and a control character included; several hooks of one event combined within the event's bound, and what a consumer cannot apply on a harness |

**Options a server cannot honour.** A case that uses a first-line option lists it under `needs`, as
`engine:option=value`. A runner whose server lacks a value (a released tplx has no Mustache escape-off setting) skips
those cases, and runs the ones that give the value under `lacks` instead (a case with `lacks` is for a server that lacks the value: a runner whose server renders it skips that case, and no case relies on a limit of the reference that it does not declare there): they expect the file served as written with the
context. `lacks` is the runner's own declaration, as `engines` is for the engines.

**Stock libraries miss three behaviours** that the Mustache specification requires, and that `knowledge.json` keeps
because they are the specification's: whitespace around the `&` of `{{ & x }}` (`mustache-spaces-in-tag`), the
first part of a dotted name looked up through the contexts and the rest only in what that finds
(`mustache-dotted-context-precedence`), and the indentation of a partial that is not alone on its line
(`mustache-partial-inline`). A runner on such a library names the cases it does not run, with the reason.

Error classes:

- reading: `invalid-utf8`, `no-format-named`, `unsupported-format`, `parse-error`, `not-a-mapping`,
  `null-value`, `duplicate-key`, `non-string-key`, `datetime-value`, `non-finite-float`,
  `integer-range`, `invalid-unicode`, `yaml-tag`, `yaml-anchor`, `yaml-merge-key`,
  `yaml-directive`, `too-deep`, `too-large`, `dotenv-syntax`, `env-script-output`,
  `unterminated-front-matter`, `malformed-fence`, and for an overlay's files `two-manifests`;
- templating: `invalid-option`, and `invalid-utf8` and `too-large` as reading;
- substituting, in `dotenv` reading cases and when applying: `undefined-variable`,
  `secret-placeholder`, `invalid-pattern`;
- digest: `symlink`, `special-file`, `non-utf8-name`, `invalid-name`, `case-collision`, and from an archive
  `duplicate-member` and `name-mismatch`;
- dependency files: `invalid-requirements`, `partial-lock`;
- applying: `unresolved-reference`, `invalid-reference`, `missing-file`, `invalid-env-file`,
  `env-path-conflict`, `reserved-variable`;
- resolving: `cycle`, `invalid-source`;
- skills: `skill-name`, `skill-duplicate`, `skill-ambiguous`, `skill-case`, `local-source`,
  `source-credentials`, `ref-not-allowed` and `manifest-file` in a manifest, and when one is fetched `pin-mismatch`,
  `not-a-skill`, `skill-unreadable`, `skill-name-mismatch`;
- catalogs: `not-a-catalog` and the reading classes for a whole catalog; for an entry
  `invalid-name`, `duplicate-name`, `invalid-entry`, `invalid-source`, `invalid-pin`,
  `ref-not-allowed`, `leaves-repository`, `local-source`, `source-credentials`; for several catalogs `invalid-label`,
  and for a requested name `ambiguous`, `not-found`;
- icons: `icon-format`, `icon-too-large`, `icon-mismatch`, `icon-unreadable`, `icon-dimensions`;
- knowledge: `invalid-arguments`, `invalid-path`, `unknown-overlay`, `ambiguous`, `not-found`, `link`, `not-text`,
  `too-large`, `include-error`, `invalid-option`, `template-error`, `line-range`; in a search entry `unavailable` and
  `mode-unavailable`; the rules of an answer `overlays`, `mode`, `top`, `path-limit`, `not-knowledge`, `range`, `text`,
  `inert` and `shape`;
- hooks: a run fails with `event-timeout`, `not-run`, `payload-too-large`, `timeout`, `too-large`,
  `exit`, `grant` or `output`; reports are `hook-not-allowed`, `env-script-not-allowed`, `hook-unsupported`, `hook-partial`,
  `hook-failed`, `hook-not-applied` and `hook-ask-denied`, and the non-default setting `hook`; a `pre-env` refusal
  is `hook-refused` when applying.

`python -m pytest tests/test_vectors.py tests/test_digest.py` runs them through this repository's
reference reader.
