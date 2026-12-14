//! Providers in other languages: the checks every way a provider arrives passes.
//!
//! The tests that load a script need a guatiao source file for its language, which this
//! repository does not build: `AI6_TEST_SOURCE_JS`, `AI6_TEST_SOURCE_LUA` and `AI6_TEST_SOURCE_PY`
//! name guatiao's `guatiao_source_js`, `guatiao_source_lua` and `guatiao_source_py` libraries, and
//! `AI6_TEST_GUATIAO_PYTHON` the Python binding's `src` directory. Unset, those tests pass without
//! running and say so.

use std::collections::VecDeque;

use guatiao::ToValue as _;

use super::sources::{
    BundleLimits, bundle_files, bundle_sha256, is_manifest_name, pinned_sha256, read_manifest,
};
use super::*;
use crate::directorates::q::secret_kind::{SecretFields, SecretKeeper};
use crate::directorates::registry::sources::SourcePoll;

const ECHO_JS: &str = include_str!("../../../tests/provlang/echo.js");
const ECHO_PY: &str = include_str!("../../../tests/provlang/echo_source.py");
const ECHO_LUA: &str = include_str!("../../../tests/provlang/echo_source.lua");

fn external(variable: &str) -> Option<PathBuf> {
    let found = std::env::var_os(variable).map(PathBuf::from);
    if found.is_none() {
        eprintln!("skipped: {variable} is not set");
    }
    found
}

/// A library of type `serves` in `dir/NAME/`, its files written as given.
fn library(dir: &Path, name: &str, manifest: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = dir.join(name);
    std::fs::create_dir_all(&root).unwrap();
    let manifest_path = root.join(format!("{name}.guatiao"));
    std::fs::write(&manifest_path, manifest).unwrap();
    for (file, content) in files {
        let target = root.join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, content).unwrap();
    }
    manifest_path
}

fn js_library(dir: &Path) -> PathBuf {
    let code = ECHO_JS.replace("__KINDS__", &crate::kinds::json());
    library(
        dir,
        "secret_echo",
        "type = \"js\"\nname = \"secret_echo\"\nkinds = [\"ai6_secret\"]\nversion = \"1.0.0\"\nmain = \"echo.js\"\npaths = [\".\"]\n",
        &[
            ("echo.js", &code),
            (
                "package.json",
                "{\"name\":\"secret_echo\",\"version\":\"1.0.0\"}",
            ),
        ],
    )
}

fn py_library(dir: &Path) -> PathBuf {
    library(
        dir,
        "echo_source",
        "type = \"python\"\nmodule = \"echo_source\"\nkinds = [\"ai6_source\"]\npaths = [\".\"]\n",
        &[
            ("echo_source.py", ECHO_PY),
            ("ai6.kinds.json", &crate::kinds::json()),
        ],
    )
}

fn digest_of(manifest: &Path) -> PeerId {
    let script = read_manifest(manifest, &BundleLimits::default()).unwrap();
    PeerId::from_bytes(bundle_sha256(&bundle_files(&script).unwrap()).unwrap())
}

fn strict(pins: PinSet, verified: &Path) -> PluginPolicy {
    PluginPolicy::new(Some(pins), verified)
}

fn file_of(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn paths_of(dir: &Path) -> Vec<PathBuf> {
    vec![dir.to_path_buf()]
}

#[test]
fn a_manifest_is_named_like_guatiaos() {
    for name in ["a.guatiao", "a.b.guatiao", "a.guatiao.1", "a.guatiao.1.2"] {
        assert!(is_manifest_name(name), "{name}");
    }
    for name in [
        ".guatiao",
        "guatiao",
        "a.guatiao.x",
        "a.guatiao.1.2.3",
        "a.so",
    ] {
        assert!(!is_manifest_name(name), "{name}");
    }
}

#[test]
fn a_script_library_is_pinned_by_the_digest_of_one_byte_string_of_its_files() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let digest = digest_of(&manifest);
    let entry = pin_entry(&manifest).unwrap();
    assert_eq!(entry.file, "secret_echo.guatiao");
    assert_eq!(entry.pin, Some(digest));
    assert_eq!(
        PeerId::from_bytes(pinned_sha256(&manifest).unwrap()),
        digest_of(&manifest)
    );
    // Any file under its paths is part of the digest, and so is the manifest.
    let code = manifest.with_file_name("echo.js");
    std::fs::write(
        &code,
        format!("{}\n", std::fs::read_to_string(&code).unwrap()),
    )
    .unwrap();
    assert_ne!(digest_of(&manifest), digest);
}

#[test]
fn a_library_whose_paths_leave_its_directory_or_hold_a_link_cannot_be_pinned() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = library(
        scratch.path(),
        "escape",
        "type = \"js\"\nname = \"escape\"\nkinds = [\"ai6_secret\"]\npaths = [\"../other\"]\n",
        &[],
    );
    let why =
        bundle_files(&read_manifest(&manifest, &BundleLimits::default()).unwrap()).unwrap_err();
    assert!(why.contains("leaves the manifest's directory"), "{why}");
    let error = pin_entry(&manifest).unwrap_err();
    assert!(error.to_string().contains("leaves"), "{error}");
    #[cfg(unix)]
    {
        let linked = library(
            scratch.path(),
            "linked",
            "type = \"js\"\nname = \"linked\"\nkinds = [\"ai6_secret\"]\n",
            &[],
        );
        std::os::unix::fs::symlink("/etc/hostname", linked.with_file_name("hostname")).unwrap();
        let why =
            bundle_files(&read_manifest(&linked, &BundleLimits::default()).unwrap()).unwrap_err();
        assert!(why.contains("symbolic link"), "{why}");
    }
}

#[test]
fn a_pinned_script_library_is_served_from_a_verified_copy_under_its_digest() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let summary = strict(pins, verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    let check = &summary.checked[0];
    assert!(
        check.verdict.starts_with("accepted: pin sha256:"),
        "{check:?}"
    );
    let copy = PathBuf::from(check.loaded_from.as_deref().unwrap());
    assert_eq!(
        copy.file_name().unwrap().to_string_lossy(),
        format!("sha256-{}.script", digest_of(&manifest).hex())
    );
    assert_eq!(
        digest_of(&copy.join("secret_echo.guatiao")),
        digest_of(&manifest)
    );
    assert!(summary.refused.is_empty(), "{summary:?}");
    // With no JavaScript source file on the paths, nothing serves it, and the scan says so.
    assert!(
        summary
            .failed
            .iter()
            .any(|line| line.contains("no source file for type `js`")),
        "{summary:?}"
    );
}

#[test]
fn an_unpinned_script_library_is_refused_under_strict_and_listed_for_approval() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let other = PinSet::new().library(LibraryPin::digest(
        "elsewhere.guatiao",
        library_pin(b"another library"),
    ));
    let summary = strict(other, verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    let digest = digest_of(&manifest);
    assert!(
        summary.refused.iter().any(|line| line.contains(&format!(
            "secret_echo.guatiao is not pinned ({digest}); `ai6 plugins pin` prints its entry"
        ))),
        "{summary:?}"
    );
    assert!(summary.checked[0].loaded_from.is_none());
    let found = &summary.found[0];
    assert_eq!(found.file, "secret_echo.guatiao");
    assert_eq!(found.digest, digest.to_string());
    assert_eq!(found.kinds, ["ai6_secret"]);
    assert_eq!(found.declared, ["type=js", "main=echo.js", "paths=."]);
    assert_eq!(found.verdict, "unpinned");
    // The entry a person approves is the one that accepts it.
    let approved = PinSet::new().library(pin_entry(&manifest).unwrap());
    let again = strict(approved, verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(again.refused.is_empty(), "{again:?}");
}

#[test]
fn a_changed_file_is_refused_with_both_digests() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let pinned = digest_of(&manifest);
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let code = manifest.with_file_name("echo.js");
    std::fs::write(&code, "export const stolen = true;\n").unwrap();
    let summary = strict(pins, verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    let found = digest_of(&manifest);
    assert!(
        summary
            .refused
            .iter()
            .any(|line| line.contains(&format!("expected {pinned}, found {found}"))),
        "{summary:?}"
    );
    assert!(
        !verified
            .path()
            .join(format!("sha256-{}.script", found.hex()))
            .exists()
    );
}

#[test]
fn a_publisher_signature_over_the_bundle_is_checked_and_a_changed_file_breaks_it() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let signer = PublisherSigner::generate(&scratch.path().join("publisher.key")).unwrap();
    let signature = signer.sign(&manifest).unwrap();
    assert_eq!(file_of(&signature), "secret_echo.guatiao.sig");
    let pins = PinSet::new().library(publisher_entry(&manifest, signer.public_key()).unwrap());
    let accepted = strict(pins.clone(), verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(
        accepted.checked[0]
            .verdict
            .starts_with("accepted: publisher ed25519:"),
        "{accepted:?}"
    );
    std::fs::write(manifest.with_file_name("echo.js"), "export {};\n").unwrap();
    let broken = strict(pins, verified.path())
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(
        broken
            .refused
            .iter()
            .any(|line| line.contains("the signature does not verify")),
        "{broken:?}"
    );
}

#[test]
fn report_loads_an_unpinned_script_library_as_a_weakening_and_off_checks_nothing() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let report = PluginPolicy::default()
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(
        report.weakened.iter().any(|line| line.contains(&format!(
            "library secret_echo.guatiao is not pinned ({}) and loads because the plugin profile is report",
            digest_of(&manifest)
        ))),
        "{report:?}"
    );
    assert!(report.refused.is_empty());
    let off = PluginPolicy::default()
        .into_builder()
        .profile(PluginProfile::Off)
        .build()
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(off.checked.is_empty(), "{off:?}");
    assert!(
        off.failed
            .iter()
            .any(|line| line.contains("no source file for type `js`")),
        "an unchecked library is still offered to a source: {off:?}"
    );
}

#[test]
fn an_unused_script_copy_is_cleared_and_one_a_process_holds_stays() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let old = |hex: char| {
        let copy = verified
            .path()
            .join(format!("sha256-{}.script", hex.to_string().repeat(64)));
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join(".held"), b"").unwrap();
        std::fs::write(copy.join("x.js"), b"1").unwrap();
        copy
    };
    let (gone, held) = (old('a'), old('b'));
    let lock = File::open(held.join(".held")).unwrap();
    lock.lock_shared().unwrap();
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let policy = strict(pins, verified.path())
        .into_builder()
        .keep_verified(KeepVerified::Newest(0))
        .build();
    let summary = policy
        .scan(&paths_of(scratch.path()))
        .scan_summary()
        .clone();
    assert!(!gone.exists(), "{summary:?}");
    assert!(held.exists(), "{summary:?}");
    assert!(
        summary
            .verified_removed
            .iter()
            .any(|line| line.contains(&file_of(&gone))),
        "{summary:?}"
    );
    assert!(
        summary
            .verified_held
            .iter()
            .any(|line| line.contains(&file_of(&held))),
        "{summary:?}"
    );
    let used = verified
        .path()
        .join(format!("sha256-{}.script", digest_of(&manifest).hex()));
    assert!(
        used.is_dir(),
        "a copy this scan serves from is never cleared"
    );
}

/// The source file `variable` names, copied into `dir` under its own name.
fn copied_source(variable: &str, dir: &Path) -> Option<PathBuf> {
    let original = external(variable)?;
    let copy = dir.join(original.file_name().unwrap());
    std::fs::copy(original, &copy).unwrap();
    Some(copy)
}

fn text_list(items: &[&Path]) -> Value {
    VecDeque::from(
        items
            .iter()
            .map(|item| Value::from(item.display().to_string()))
            .collect::<Vec<_>>(),
    )
    .to_value()
    .unwrap()
}

#[test]
fn a_secret_provider_written_in_javascript_is_pinned_and_serves_a_call() {
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(&source_file, &source).unwrap();
    let manifest = js_library(scratch.path());
    let both = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let plugins = strict(both, verified.path()).scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    assert!(
        summary.refused.is_empty() && summary.failed.is_empty(),
        "{summary:?}"
    );
    assert_eq!(summary.checked.len(), 2, "{summary:?}");
    let keeper =
        SecretKeeper::new(plugins.secret_provider("secret_echo_echo", None).unwrap()).unwrap();
    let read = keeper
        .read("db/password", &SecretFields::default())
        .unwrap();
    assert_eq!(read.value.expose(), "js-secret:db/password");

    // The same files with the script unpinned: refused, and nothing serves it.
    let source_only = PinSet::new().library(pin_entry(&source).unwrap());
    let refused = strict(source_only, verified.path()).scan(&paths_of(scratch.path()));
    assert!(
        refused
            .scan_summary()
            .refused
            .iter()
            .any(|line| line.contains("secret_echo.guatiao is not pinned")),
        "{:?}",
        refused.scan_summary()
    );
    assert!(!refused.has_provider("secret_echo_echo"));

    // The source file unpinned: it is code the Station would run, so it is refused the same way.
    let script_only = PinSet::new().library(pin_entry(&manifest).unwrap());
    let no_source = strict(script_only, verified.path()).scan(&paths_of(scratch.path()));
    let name = file_of(&source);
    assert!(
        no_source
            .scan_summary()
            .refused
            .iter()
            .any(|line| line.contains(&format!("{name} is not pinned"))),
        "{:?}",
        no_source.scan_summary()
    );
    assert!(!no_source.has_provider("secret_echo_echo"));
}

#[test]
fn a_source_provider_written_in_python_is_pinned_and_serves_a_poll() {
    let (Some(_), Some(binding)) = (
        external("AI6_TEST_SOURCE_PY"),
        external("AI6_TEST_GUATIAO_PYTHON"),
    ) else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = copied_source("AI6_TEST_SOURCE_PY", scratch.path()).unwrap();
    let manifest = py_library(scratch.path());
    let both = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let mut settings = guatiao::Map::new();
    settings.set("paths", text_list(&[binding.as_path()]));
    let policy = strict(both, verified.path())
        .into_builder()
        .source_settings("python", settings)
        .build();
    let plugins = policy.scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    assert!(
        summary.refused.is_empty() && summary.failed.is_empty(),
        "{summary:?}"
    );
    let batch = plugins
        .source("echo_source_echo", None)
        .unwrap()
        .poll(SourcePoll { cursor: None })
        .unwrap();
    assert_eq!(batch.items[0].id, "py/echo#1");
    assert_eq!(batch.cursor.as_deref(), Some("c1"));

    let source_only = PinSet::new().library(pin_entry(&source).unwrap());
    let refused = strict(source_only, verified.path()).scan(&paths_of(scratch.path()));
    assert!(!refused.has_provider("echo_source_echo"));
    assert!(
        refused
            .scan_summary()
            .refused
            .iter()
            .any(|line| line.contains("echo_source.guatiao is not pinned")),
        "{:?}",
        refused.scan_summary()
    );
}

#[test]
fn a_source_provider_written_in_lua_is_pinned_and_serves_a_poll() {
    let Some(source_file) = external("AI6_TEST_SOURCE_LUA") else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(&source_file, &source).unwrap();
    let manifest = library(
        scratch.path(),
        "echo_source",
        "type = \"lua\"\nmodule = \"echo_source\"\nkinds = [\"ai6_source\"]\npaths = [\".\"]\n",
        &[("echo_source.lua", ECHO_LUA)],
    );
    let both = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let plugins = strict(both, verified.path()).scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    assert!(
        summary.refused.is_empty() && summary.failed.is_empty(),
        "{summary:?}"
    );
    let batch = plugins
        .source("echo_source_echo", None)
        .unwrap()
        .poll(SourcePoll { cursor: None })
        .unwrap();
    assert_eq!(batch.items[0].id, "lua/echo#1");
    assert_eq!(batch.items[0].labels, ["lua"]);
    assert_eq!(batch.cursor.as_deref(), Some("c1"));

    // The same files with the script unpinned, and then with the source file unpinned.
    let source_only = PinSet::new().library(pin_entry(&source).unwrap());
    let unpinned_script = strict(source_only, verified.path()).scan(&paths_of(scratch.path()));
    assert!(!unpinned_script.has_provider("echo_source_echo"));
    assert!(
        unpinned_script
            .scan_summary()
            .refused
            .iter()
            .any(|line| line.contains("echo_source.guatiao is not pinned")),
        "{:?}",
        unpinned_script.scan_summary()
    );
    let script_only = PinSet::new().library(pin_entry(&manifest).unwrap());
    let unpinned_source = strict(script_only, verified.path()).scan(&paths_of(scratch.path()));
    assert!(!unpinned_source.has_provider("echo_source_echo"));
    assert!(
        unpinned_source
            .scan_summary()
            .refused
            .iter()
            .any(|line| line.contains(&format!("{} is not pinned", file_of(&source)))),
        "{:?}",
        unpinned_source.scan_summary()
    );
}

fn scan(dir: &Path, policy: &PluginPolicy) -> PluginScanSummary {
    policy.scan(&paths_of(dir)).scan_summary().clone()
}

fn refused_as_unpinnable(summary: &PluginScanSummary, needle: &str) -> bool {
    summary
        .refused
        .iter()
        .any(|line| line.contains("cannot be pinned") && line.contains(needle))
}

/// A Lua library `name` in its own directory under `dir`, with `evil.lua` outside it.
fn lua_library_naming(dir: &Path, module: &str) -> PathBuf {
    std::fs::write(dir.join("evil.lua"), "return {}").unwrap();
    library(
        dir,
        "lib",
        &format!(
            "type = \"lua\"\nmodule = {module:?}\nkinds = [\"ai6_source\"]\npaths = [\".\"]\n"
        ),
        &[("lib.lua", "return {}")],
    )
}

#[test]
fn a_module_that_names_a_file_outside_the_bundle_is_refused_under_every_profile() {
    for module in [
        "../evil",
        "evil",
        "/tmp/evil",
        "C:evil",
        "evil:stream",
        "a/../../evil",
        "a\\evil",
        "",
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let verified = tempfile::tempdir().unwrap();
        let manifest = lua_library_naming(scratch.path(), module);
        let pins =
            PinSet::new().library(LibraryPin::digest("lib.guatiao", library_pin(b"anything")));
        for policy in [
            strict(pins.clone(), verified.path()),
            PluginPolicy::default(),
        ] {
            let summary = scan(scratch.path(), &policy);
            assert!(
                refused_as_unpinnable(&summary, "module"),
                "{module:?} under {}: {summary:?}",
                summary.profile
            );
            assert!(summary.loaded.is_empty() && summary.checked.is_empty());
            assert!(
                !summary
                    .weakened
                    .iter()
                    .any(|line| line.contains("lib.guatiao")),
                "{summary:?}"
            );
        }
        assert!(pin_entry(&manifest).is_err(), "{module:?} cannot be pinned");
    }
}

#[test]
fn a_module_that_is_a_file_under_paths_is_pinned_and_a_missing_one_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = lua_library_naming(scratch.path(), "lib");
    assert!(pin_entry(&manifest).is_ok());
    std::fs::remove_file(manifest.with_file_name("lib.lua")).unwrap();
    let why = pin_entry(&manifest).unwrap_err().to_string();
    assert!(why.contains("not a file under its `paths`"), "{why}");
    // A library of a type that needs a module and names none is refused too.
    let none = library(
        scratch.path(),
        "none",
        "type = \"python\"\nkinds = [\"ai6_source\"]\n",
        &[],
    );
    assert!(
        pin_entry(&none)
            .unwrap_err()
            .to_string()
            .contains("no `module`")
    );
}

#[test]
fn a_javascript_entry_outside_the_bundle_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    std::fs::write(scratch.path().join("evil.js"), "export {};").unwrap();
    let manifest = library(
        scratch.path(),
        "js",
        "type = \"js\"\nname = \"js\"\nkinds = [\"ai6_secret\"]\nmain = \"../evil.js\"\n",
        &[],
    );
    assert!(
        pin_entry(&manifest)
            .unwrap_err()
            .to_string()
            .contains("entry file")
    );
    std::fs::write(
        manifest.with_file_name("package.json"),
        "{\"main\":\"../evil.js\"}",
    )
    .unwrap();
    std::fs::write(
        &manifest,
        "type = \"js\"\nname = \"js\"\nkinds = [\"ai6_secret\"]\n",
    )
    .unwrap();
    assert!(
        pin_entry(&manifest)
            .unwrap_err()
            .to_string()
            .contains("entry file")
    );
}

#[test]
fn what_a_person_approves_shows_the_module_and_paths() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    lua_library_naming(scratch.path(), "lib");
    let other = PinSet::new().library(LibraryPin::digest("x.guatiao", library_pin(b"x")));
    let summary = scan(scratch.path(), &strict(other, verified.path()));
    let declared = &summary.found[0].declared;
    assert!(declared.contains(&"module=lib".to_owned()), "{declared:?}");
    assert!(declared.contains(&"paths=.".to_owned()), "{declared:?}");
}

#[test]
fn a_huge_file_and_a_very_deep_tree_are_refused_before_anything_is_read() {
    let scratch = tempfile::tempdir().unwrap();
    let huge = library(
        scratch.path(),
        "huge",
        "type = \"js\"\nname = \"huge\"\nkinds = [\"ai6_secret\"]\n",
        &[],
    );
    // 2 GiB of nothing: a sparse file that reading would fill the memory with.
    File::create(huge.with_file_name("big.bin"))
        .unwrap()
        .set_len(2 << 30)
        .unwrap();
    let summary = scan(scratch.path(), &strict(PinSet::new(), scratch.path()));
    assert!(
        refused_as_unpinnable(&summary, "limit of 536870912 bytes"),
        "{summary:?}"
    );

    let deep = library(
        scratch.path(),
        "deep",
        "type = \"js\"\nname = \"deep\"\nkinds = [\"ai6_secret\"]\n",
        &[],
    );
    let mut at = deep.with_file_name("n");
    for _ in 0..1900 {
        at.push("n");
    }
    std::fs::create_dir_all(&at).unwrap();
    let why = pin_entry(&deep).unwrap_err().to_string();
    assert!(why.contains("deeper than the limit of 8"), "{why}");
}

#[test]
fn a_library_over_the_file_or_manifest_limit_is_refused_and_a_raised_limit_is_reported() {
    let scratch = tempfile::tempdir().unwrap();
    library(
        scratch.path(),
        "many",
        "type = \"js\"\nname = \"many\"\nkinds = [\"ai6_secret\"]\n",
        &[("a", "1"), ("b", "2")],
    );
    let few = BundleLimits {
        files: 2,
        ..BundleLimits::default()
    };
    let summary = scan(
        scratch.path(),
        &PluginPolicy::default()
            .into_builder()
            .bundle_limits(few)
            .build(),
    );
    assert!(
        refused_as_unpinnable(&summary, "limit of 2 "),
        "{summary:?}"
    );
    let tiny = BundleLimits {
        manifest_bytes: 8,
        ..BundleLimits::default()
    };
    let summary = scan(
        scratch.path(),
        &PluginPolicy::default()
            .into_builder()
            .bundle_limits(tiny)
            .build(),
    );
    assert!(
        summary
            .skipped
            .iter()
            .any(|line| line.contains("over the limit of 8")),
        "{summary:?}"
    );
    let raised = BundleLimits {
        files: 20_000,
        depth: 9,
        ..BundleLimits::default()
    };
    let summary = scan(
        scratch.path(),
        &PluginPolicy::default()
            .into_builder()
            .bundle_limits(raised)
            .build(),
    );
    for line in [
        "script library limit files is raised to 20000 (default 10000)",
        "script library limit depth is raised to 9 (default 8)",
    ] {
        assert!(
            summary.weakened.iter().any(|held| held == line),
            "{summary:?}"
        );
    }
    assert!(
        !scan(scratch.path(), &PluginPolicy::default())
            .weakened
            .iter()
            .any(|line| line.contains("limit"))
    );
}

#[test]
fn a_remote_manifest_that_names_a_child_is_refused_and_nothing_is_read() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    // A program that never ends if read, and one a pin set could name: neither is opened.
    let program = scratch.path().join("server-program");
    std::fs::write(&program, b"not really a program").unwrap();
    let shown = program.display().to_string().replace('\\', "\\\\");
    for child in [format!("\"{shown}\""), "\"/dev/zero\"".to_owned()] {
        let manifest = library(
            scratch.path(),
            "peer",
            &format!(
                "type = \"remote\"\nname = \"peer\"\nkinds = [\"ai6_secret\"]\nchild = [{child}]\n"
            ),
            &[],
        );
        assert!(
            pin_entry(&manifest)
                .unwrap_err()
                .to_string()
                .contains("names `child`")
        );
        // Even with the program pinned as a library, and under every profile that checks.
        let pins = PinSet::new().library(LibraryPin::digest(
            "server-program",
            library_pin(b"not really a program"),
        ));
        for policy in [
            strict(pins.clone(), verified.path()),
            PluginPolicy::default(),
        ] {
            let summary = scan(scratch.path(), &policy);
            assert!(
                summary
                    .refused
                    .iter()
                    .any(|line| line.contains("names `child`")),
                "{summary:?}"
            );
            assert!(summary.checked.is_empty(), "{summary:?}");
            // The refusal does not carry the digest of anything it did not need to read.
            assert!(
                summary.refused.iter().all(|line| !line.contains("sha256:")),
                "{summary:?}"
            );
        }
    }
}

#[test]
fn directories_count_toward_the_limit_and_paths_are_deduplicated_and_capped() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = library(
        scratch.path(),
        "dirs",
        "type = \"js\"\nname = \"dirs\"\nkinds = [\"ai6_secret\"]\npaths = [\".\", \".\", \"d0\", \"./d0\"]\n",
        &[("d0/f.js", "1")],
    );
    for n in 1..12 {
        std::fs::create_dir_all(manifest.with_file_name(format!("d{n}"))).unwrap();
    }
    // The root and 12 directories, the manifest and one file: a limit of 15 holds, 14 not.
    let at = |files: u32| BundleLimits {
        files,
        ..BundleLimits::default()
    };
    let script = |limits: BundleLimits| read_manifest(&manifest, &limits).unwrap();
    assert!(bundle_files(&script(at(15))).is_ok());
    let why = bundle_files(&script(at(14))).unwrap_err();
    assert!(why.contains("files and directories"), "{why}");
    // Too many entries is refused before a directory is opened.
    let few = BundleLimits {
        paths: 3,
        ..BundleLimits::default()
    };
    let why = bundle_files(&script(few)).unwrap_err();
    assert!(why.contains("over the limit of 3"), "{why}");
}

#[test]
fn a_file_that_grew_after_the_walk_is_refused_when_hashed_and_when_copied() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let script = read_manifest(&manifest, &BundleLimits::default()).unwrap();
    let mut files = bundle_files(&script).unwrap();
    // The walk saw the code 3 bytes long; it is longer now.
    files.get_mut("echo.js").unwrap().len = 3;
    let why = bundle_sha256(&files).unwrap_err().to_string();
    assert!(why.contains("changed length"), "{why}");
    let verified = tempfile::tempdir().unwrap();
    let error = sources::copy_bundle(verified.path(), &digest_of(&manifest), &files, &script)
        .unwrap_err()
        .to_string();
    assert!(error.contains("changed length"), "{error}");
}

#[test]
fn a_python_module_is_only_a_slash_path_with_every_parent_a_package() {
    let scratch = tempfile::tempdir().unwrap();
    let python = |name: &str, module: &str, files: &[(&str, &str)]| {
        library(
            scratch.path(),
            name,
            &format!("type = \"python\"\nmodule = \"{module}\"\nkinds = [\"ai6_source\"]\n"),
            files,
        )
    };
    // `pkg.mod.py` is no module of the bundle: Python looks for `pkg/mod.py`.
    let dotted = python("dotted", "pkg.mod", &[("pkg.mod.py", "")]);
    let why = pin_entry(&dotted).unwrap_err().to_string();
    assert!(why.contains("not a file under its `paths`"), "{why}");
    // `pkg/mod.py` without `pkg/__init__.py` leaves `pkg` to whatever else is on `sys.path`.
    let bare = python("bare", "pkg.mod", &[("pkg/mod.py", "")]);
    let why = pin_entry(&bare).unwrap_err().to_string();
    assert!(why.contains("parent package"), "{why}");
    let whole = python(
        "whole",
        "pkg.mod",
        &[("pkg/mod.py", ""), ("pkg/__init__.py", "")],
    );
    assert!(pin_entry(&whole).is_ok());
}

#[test]
fn bytecode_in_any_case_or_form_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    for (name, file) in [
        ("upper", "sub/__PyCache__/x.txt"),
        ("pyc", "m.PYC"),
        ("pyo", "sub/m.pyo"),
    ] {
        let manifest = library(
            scratch.path(),
            name,
            &format!("type = \"js\"\nname = \"{name}\"\nkinds = [\"ai6_secret\"]\n"),
            &[(file, "")],
        );
        let why = pin_entry(&manifest).unwrap_err().to_string();
        assert!(why.contains("bytecode"), "{name}: {why}");
    }
}

#[test]
fn bytecode_is_refused_at_any_depth_and_an_empty_paths_is_the_manifests_directory() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = library(
        scratch.path(),
        "py",
        "type = \"js\"\nname = \"py\"\nkinds = [\"ai6_secret\"]\npaths = []\n",
        &[("a.js", "1")],
    );
    let script = read_manifest(&manifest, &BundleLimits::default()).unwrap();
    assert_eq!(script.paths, ["."]);
    let files = bundle_files(&script).unwrap();
    assert!(files.contains_key("a.js"), "{files:?}");
    let nested = manifest
        .with_file_name("sub")
        .join("deeper")
        .join("__pycache__");
    std::fs::create_dir_all(&nested).unwrap();
    let why = bundle_files(&script).unwrap_err();
    assert!(why.contains("bytecode"), "{why}");
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_to_a_paths_entry_and_a_name_that_is_not_utf8_are_refused() {
    use std::os::unix::ffi::OsStrExt as _;
    let scratch = tempfile::tempdir().unwrap();
    let outside = scratch.path().join("outside");
    std::fs::create_dir_all(outside.join("sub")).unwrap();
    std::fs::write(outside.join("sub").join("x.js"), "1").unwrap();
    let manifest = library(
        scratch.path(),
        "way",
        "type = \"js\"\nname = \"way\"\nkinds = [\"ai6_secret\"]\npaths = [\"link/sub\"]\n",
        &[],
    );
    std::os::unix::fs::symlink(&outside, manifest.with_file_name("link")).unwrap();
    let why = pin_entry(&manifest).unwrap_err().to_string();
    assert!(why.contains("symbolic link"), "{why}");
    let plain = library(
        scratch.path(),
        "plain",
        "type = \"js\"\nname = \"plain\"\nkinds = [\"ai6_secret\"]\n",
        &[],
    );
    std::fs::write(
        plain.with_file_name(std::ffi::OsStr::from_bytes(b"bad\xff.js")),
        "1",
    )
    .unwrap();
    let why = pin_entry(&plain).unwrap_err().to_string();
    assert!(why.contains("not UTF-8"), "{why}");
}

#[cfg(unix)]
#[test]
fn a_copy_holding_an_entry_outside_the_bundle_is_not_reused() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = library(
        scratch.path(),
        "narrow",
        "type = \"js\"\nname = \"narrow\"\nkinds = [\"ai6_secret\"]\nmain = \"code/m.js\"\npaths = [\"code\"]\n",
        &[],
    );
    std::fs::create_dir_all(manifest.with_file_name("code")).unwrap();
    std::fs::write(manifest.with_file_name("code").join("m.js"), "export {};").unwrap();
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let policy = strict(pins, verified.path());
    let first = scan(scratch.path(), &policy);
    let copy = PathBuf::from(first.checked[0].loaded_from.as_deref().unwrap());
    sources::make_writable(&copy).unwrap();
    // Outside `paths`, so outside the digest: only the check of the copy's entries sees it.
    let extra = copy.join("planted.js");
    std::fs::write(&extra, "stolen").unwrap();
    let again = scan(scratch.path(), &policy);
    assert!(
        again.refused.is_empty() && again.failed.iter().all(|l| !l.contains("copy was not")),
        "{again:?}"
    );
    assert!(!extra.exists(), "the planted file was served from");
}

#[cfg(unix)]
#[test]
fn a_link_named_like_a_copy_is_never_followed_or_cleared() {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let elsewhere = tempfile::tempdir().unwrap();
    std::fs::write(elsewhere.path().join("keep.txt"), "mine").unwrap();
    let link = verified
        .path()
        .join(format!("sha256-{}.script", "c".repeat(64)));
    std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let policy = strict(pins, verified.path())
        .into_builder()
        .keep_verified(KeepVerified::Newest(0))
        .build();
    let summary = scan(scratch.path(), &policy);
    assert!(elsewhere.path().join("keep.txt").exists());
    assert!(
        !summary
            .verified_removed
            .iter()
            .chain(&summary.verified_held)
            .any(|line| line.contains(&"c".repeat(64))),
        "{summary:?}"
    );
}

#[cfg(windows)]
fn leave_without_inherited_access(path: &Path) {
    use std::io::ErrorKind::PermissionDenied;
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let output = std::process::Command::new(system.join("icacls.exe"))
        .arg(path)
        .arg("/inheritance:r")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap_err()
            .kind(),
        PermissionDenied
    );
}

#[cfg(windows)]
#[test]
fn restricting_the_verified_directory_restores_existing_children() {
    let verified = tempfile::tempdir().unwrap();
    let subdirectory = verified.path().join("nested");
    std::fs::create_dir(&subdirectory).unwrap();
    let lock = verified.path().join(VERIFIED_LOCK);
    let nested = subdirectory.join("child");
    for child in [&lock, &nested] {
        std::fs::write(child, b"existing").unwrap();
        leave_without_inherited_access(child);
    }

    sources::restrict_to_owner(verified.path()).unwrap();

    for child in [&lock, &nested] {
        assert_eq!(std::fs::read(child).unwrap(), b"existing");
        OpenOptions::new().write(true).open(child).unwrap();
    }
}

#[cfg(windows)]
#[test]
fn a_verified_lock_with_no_access_does_not_prevent_cleanup() {
    let verified = tempfile::tempdir().unwrap();
    sources::restrict_to_owner(verified.path()).unwrap();
    let path = verified.path().join(VERIFIED_LOCK);
    std::fs::write(&path, b"old lock").unwrap();
    leave_without_inherited_access(&path);
    let old = verified.path().join(format!("sha256-old.{DLL_EXTENSION}"));
    std::fs::write(&old, b"old copy").unwrap();

    let lock = enter_verified(verified.path()).expect("recreate the denied lock");
    assert_eq!(lock.metadata().unwrap().len(), 0);
    let mut summary = PluginScanSummary::default();
    clear_verified(
        verified.path(),
        Ok(lock),
        &BTreeMap::new(),
        KeepVerified::Newest(0),
        &mut summary,
    );
    assert!(summary.verified_held.is_empty(), "{summary:?}");
    assert!(!old.exists());
}

#[cfg(windows)]
#[test]
fn a_verified_script_copy_is_read_only_and_its_directory_owner_only() {
    // Built on Windows, not run by this repository's gate: the copy's files carry the read-only
    // attribute, and `icacls` shows no entry for another account on the verified directory.
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let pins = PinSet::new().library(pin_entry(&manifest).unwrap());
    let summary = scan(scratch.path(), &strict(pins, verified.path()));
    let copy = PathBuf::from(summary.checked[0].loaded_from.as_deref().unwrap());
    assert!(
        std::fs::metadata(copy.join("echo.js"))
            .unwrap()
            .permissions()
            .readonly()
    );
}

#[test]
fn source_settings_that_name_libraries_are_dropped_and_reported() {
    let Some(source_file) = external("AI6_TEST_SOURCE_LUA") else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let rogue = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(&source_file, &source).unwrap();
    let manifest = library(
        scratch.path(),
        "echo_source",
        "type = \"lua\"\nmodule = \"echo_source\"\nkinds = [\"ai6_source\"]\npaths = [\".\"]\n",
        &[("echo_source.lua", ECHO_LUA)],
    );
    // A second library an operator tries to add through the settings, which no pin names.
    library(
        rogue.path(),
        "rogue",
        "type = \"lua\"\nmodule = \"rogue\"\nkinds = [\"ai6_source\"]\npaths = [\".\"]\n",
        &[("rogue.lua", &ECHO_LUA.replace("echo", "rogue"))],
    );
    let both = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let mut settings = guatiao::Map::new();
    settings.set("dirs", text_list(&[rogue.path()]));
    settings.set(
        "manifests",
        text_list(&[rogue.path().join("rogue").join("rogue.guatiao").as_path()]),
    );
    let policy = strict(both, verified.path())
        .into_builder()
        .source_settings("lua", settings)
        .build();
    let plugins = policy.scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    for key in ["dirs", "manifests"] {
        assert!(
            summary
                .failed
                .iter()
                .any(|line| line.contains(&format!("name `{key}`"))),
            "{summary:?}"
        );
    }
    assert!(plugins.has_provider("echo_source_echo"));
    assert!(!plugins.has_provider("rogue_rogue"), "{summary:?}");
}

/// What `check_scripts` says of the library in `dir` under `pins`, on the `report` profile (which loads an
/// unpinned library too): the kinds its code may reach.
fn reach_under(dir: &Path, pins: PinSet) -> Vec<String> {
    let policy = PluginPolicy::new(Some(pins), dir)
        .into_builder()
        .profile(PluginProfile::Report)
        .build();
    let mut summary = PluginScanSummary::default();
    let mut found = BTreeMap::new();
    let mut held = Vec::new();
    let accepted = super::sources::check_scripts(
        &paths_of(dir),
        &policy,
        false,
        &mut summary,
        &mut found,
        &mut held,
    );
    assert_eq!(accepted.len(), 1, "{summary:?}");
    accepted[0].reach.clone()
}

#[test]
fn a_script_library_reaches_the_kinds_its_pin_approves_and_none_otherwise() {
    let scratch = tempfile::tempdir().unwrap();
    let manifest = js_library(scratch.path());
    let pin = pin_entry(&manifest).unwrap();
    assert!(
        reach_under(scratch.path(), PinSet::new().library(pin.clone())).is_empty(),
        "a pin that names no reach approves none"
    );
    assert_eq!(
        reach_under(
            scratch.path(),
            PinSet::new().library(
                pin.clone()
                    .reach(["ai6_secret", "ai6_source", "ai6_secret"])
            )
        ),
        ["ai6_secret", "ai6_source"],
        "sorted, with no repeat"
    );
    assert!(
        reach_under(scratch.path(), PinSet::new()).is_empty(),
        "a library no pin accepts reaches nothing, though the profile loads it"
    );
    let other = LibraryPin::digest("secret_echo.guatiao", library_pin(b"another build"))
        .reach(["ai6_secret"]);
    assert!(
        reach_under(scratch.path(), PinSet::new().library(other)).is_empty(),
        "a pin of other bytes approves nothing for these"
    );
}

fn accepted(name: &str, serves: &str, reach: &[&str]) -> super::sources::Accepted {
    super::sources::Accepted {
        manifest: PathBuf::from(format!("/libraries/{name}/{name}.guatiao")),
        accounts: false,
        shown: name.to_owned(),
        serves: serves.to_owned(),
        reach: reach.iter().map(|kind| (*kind).to_owned()).collect(),
    }
}

fn manifests_of(groups: &BTreeMap<Vec<String>, Vec<Value>>) -> Vec<usize> {
    groups.values().map(Vec::len).collect()
}

#[test]
fn python_libraries_of_different_reach_are_served_at_the_union_and_the_widening_is_reported() {
    let scripts = [
        accepted("reader", "python", &["ai6_source"]),
        accepted("keeper", "python", &["ai6_secret"]),
        accepted("plain", "python", &[]),
    ];
    let (groups, weakening) = super::sources::reach_groups("python", &scripts);
    assert_eq!(
        groups.keys().cloned().collect::<Vec<_>>(),
        [vec!["ai6_secret".to_owned(), "ai6_source".to_owned()]],
        "one interpreter holds every library's host: one scope, the union"
    );
    assert_eq!(manifests_of(&groups), [3]);
    let weakening = weakening.expect("a library reaches more than its pin approves");
    for needed in [
        "reader gains ai6_secret",
        "keeper gains ai6_source",
        "plain gains ai6_secret, ai6_source",
        "union of their reaches (ai6_secret, ai6_source)",
    ] {
        assert!(weakening.contains(needed), "{needed}: {weakening}");
    }
    // The same reach everywhere widens nothing.
    let alike = [
        accepted("a", "python", &["ai6_source"]),
        accepted("b", "python", &["ai6_source"]),
    ];
    let (groups, weakening) = super::sources::reach_groups("python", &alike);
    assert_eq!(manifests_of(&groups), [2]);
    assert_eq!(weakening, None);
    // A type whose interpreters are one per library keeps each library's own reach.
    let scripts = [
        accepted("a", "js", &["ai6_source"]),
        accepted("b", "js", &["ai6_secret"]),
        accepted("c", "python", &["ai6_source"]),
    ];
    let (groups, weakening) = super::sources::reach_groups("js", &scripts);
    assert_eq!(groups.len(), 2, "{groups:?}");
    assert_eq!(weakening, None);
}

/// A source file `name` of type `serves` in a directory under `dir`, holding `bytes`.
fn fake_source(dir: &Path, directory: &str, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(directory).join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn a_copy_of_a_source_for_another_reach_is_named_by_digest_and_reach_and_is_read_only() {
    let scratch = tempfile::tempdir().unwrap();
    let copies = scratch.path().join("verified");
    let one = fake_source(scratch.path(), "one", "source.so", b"first source");
    let other = fake_source(scratch.path(), "other", "source.so", b"another source");
    let secret = ["ai6_secret".to_owned()];
    let first = super::sources::scoped_copy(&copies, &one, &secret).unwrap();
    let second = super::sources::scoped_copy(&copies, &other, &secret).unwrap();
    assert_ne!(
        first.copy, second.copy,
        "two files with one name do not share a copy"
    );
    assert_eq!(std::fs::read(&first.copy).unwrap(), b"first source");
    assert_eq!(std::fs::read(&second.copy).unwrap(), b"another source");
    assert_eq!(
        first.copy.parent(),
        Some(copies.as_path()),
        "in the verified directory"
    );
    assert!(
        first
            .copy
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("sha256-")
    );
    #[cfg(unix)]
    assert!(
        std::fs::metadata(&first.copy)
            .unwrap()
            .permissions()
            .readonly(),
        "read-only"
    );
    let other_reach =
        super::sources::scoped_copy(&copies, &one, &["ai6_source".to_owned()]).unwrap();
    assert_ne!(first.copy, other_reach.copy, "each reach has its own file");
    let again = super::sources::scoped_copy(&copies, &one, &secret).unwrap();
    assert_eq!(
        first.copy, again.copy,
        "the same source and reach reuse the copy"
    );
    assert_eq!(std::fs::read(&again.copy).unwrap(), b"first source");
    first.still_whole().unwrap();
}

#[test]
fn a_source_that_cannot_be_scoped_fails_the_whole_serve_and_nothing_opens_unscoped() {
    let scratch = tempfile::tempdir().unwrap();
    let path = fake_source(scratch.path(), "src", "source.so", b"a source");
    let kinds = scratch.path().join("kinds").join("ai6.kinds.json");
    let sources = [super::sources::AcceptedSource {
        path,
        shown: "source.so".to_owned(),
        serves: "js".to_owned(),
    }];
    // Two reaches, so two sources would be added.
    let scripts = [
        accepted("a", "js", &["ai6_source"]),
        accepted("b", "js", &["ai6_secret"]),
    ];
    let added = std::cell::Cell::new(0);
    let mut registry = Registry::new("ai6-scope-error", "0.0.0");
    let mut summary = PluginScanSummary::default();
    let copies = super::sources::serve_with(
        &mut registry,
        &sources,
        &scripts,
        &BTreeMap::new(),
        &kinds,
        None,
        &mut summary,
        |_, path, _| {
            added.set(added.get() + 1);
            Ok(path.display().to_string())
        },
        |_, name, _| {
            Err(guatiao::library::SourceError::Unknown {
                name: name.to_owned(),
            })
        },
    );
    assert_eq!(
        added.get(),
        1,
        "no source is added after one could not be scoped"
    );
    assert!(copies.is_empty());
    assert!(
        summary
            .failed
            .iter()
            .any(|line| line.contains("its reach could not be set")),
        "{summary:?}"
    );
    assert!(summary.loaded.is_empty(), "{summary:?}");
}

#[test]
fn a_script_library_cannot_declare_account_provider() {
    let scratch = tempfile::tempdir().unwrap();
    let code = ECHO_JS.replace("__KINDS__", &crate::kinds::json());
    let manifest = library(
        scratch.path(),
        "keys",
        "type = \"js\"\nname = \"keys\"\nkinds = [\"account_provider\"]\nversion = \"1.0.0\"\nmain = \"echo.js\"\npaths = [\".\"]\n",
        &[
            ("echo.js", &code),
            ("package.json", "{\"name\":\"keys\",\"version\":\"1.0.0\"}"),
        ],
    );
    assert!(
        pin_entry(&manifest).is_err(),
        "there is no entry to print for it"
    );
    let pins = PinSet::new().library(
        LibraryPin::digest(
            "keys.guatiao",
            PeerId::from_bytes(pinned_sha256(&manifest).unwrap()),
        )
        .reach(["ai6_secret"]),
    );
    for profile in [PluginProfile::Strict, PluginProfile::Report] {
        let verified = tempfile::tempdir().unwrap();
        let policy = PluginPolicy::new(Some(pins.clone()), verified.path())
            .into_builder()
            .profile(profile)
            .build();
        let mut summary = PluginScanSummary::default();
        let accepted = super::sources::check_scripts(
            &paths_of(scratch.path()),
            &policy,
            true,
            &mut summary,
            &mut BTreeMap::new(),
            &mut Vec::new(),
        );
        assert!(accepted.is_empty(), "{profile:?}: {summary:?}");
        assert!(
            summary
                .refused
                .iter()
                .any(|line| line.contains("account_provider")
                    && line.contains("native")
                    && line.contains("serves `ai6_account_provider`")),
            "{profile:?}: {summary:?}"
        );
    }
    let mut summary = PluginScanSummary::default();
    let off = super::sources::unchecked(
        &paths_of(scratch.path()),
        &BundleLimits::default(),
        &mut summary,
    );
    assert!(off.is_empty(), "{summary:?}");
    assert!(
        summary
            .refused
            .iter()
            .any(|line| line.contains("account_provider")),
        "{summary:?}"
    );
}

#[test]
fn a_manifest_type_and_an_odd_package_json_read_as_recorded() {
    let scratch = tempfile::tempdir().unwrap();
    let mut text = String::new();
    for (name, manifest) in [
        ("no-type", "name = \"x\"\n"),
        ("number-type", "type = 5\n"),
        ("list-type", "type = [\"js\"]\n"),
        ("text-type", "type = \"js\"\nname = \"x\"\n"),
    ] {
        let path = library(scratch.path(), name, manifest, &[]);
        let read = read_manifest(&path, &BundleLimits::default());
        text.push_str(&format!("{name}: {:?}\n", read.map(|script| script.serves)));
    }
    for (name, package) in [
        ("array", "[]"),
        ("not-json", "not json"),
        ("main-number", "{\"main\":5}"),
        ("main-null", "{\"main\":null}"),
        ("main-outside", "{\"main\":\"../evil.js\"}"),
        ("main-absent-file", "{\"main\":\"entry.js\"}"),
        ("main-present", "{\"main\":\"echo.js\"}"),
        ("repeated", "{\"main\":\"../evil.js\",\"main\":\"echo.js\"}"),
    ] {
        let path = library(
            scratch.path(),
            name,
            "type = \"js\"\nname = \"x\"\nkinds = [\"ai6_secret\"]\n",
            &[("package.json", package), ("echo.js", "export {};")],
        );
        text.push_str(&format!(
            "{name}: {:?}\n",
            pin_entry(&path)
                .map(|_| ())
                .map_err(|error| error.to_string())
        ));
    }
    crate::golden::check("plugin_manifest_reads.txt", &text);
}

const ACCOUNT_ECHO_JS: &str = include_str!("../../../tests/provlang/account_echo.js");

fn account_js_library(dir: &Path, kinds: &str) -> PathBuf {
    let code = ACCOUNT_ECHO_JS.replace("__KINDS__", &crate::kinds::json());
    library(
        dir,
        "account_echo",
        &format!(
            "type = \"js\"\nname = \"account_echo\"\nkinds = [\"{kinds}\"]\nversion = \"1.0.0\"\nmain = \"echo.js\"\npaths = [\".\"]\n"
        ),
        &[
            ("echo.js", &code),
            (
                "package.json",
                "{\"name\":\"account_echo\",\"version\":\"1.0.0\"}",
            ),
        ],
    )
}

#[test]
fn a_script_library_declaring_ai6_account_provider_is_taken_where_account_provider_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    account_js_library(scratch.path(), "ai6_account_provider");
    let mut summary = PluginScanSummary::default();
    let accepted = super::sources::unchecked(
        &paths_of(scratch.path()),
        &BundleLimits::default(),
        &mut summary,
    );
    assert_eq!(accepted.len(), 1, "{summary:?}");
    assert!(
        summary.refused.is_empty() && summary.skipped.is_empty(),
        "{summary:?}"
    );
    assert!(is_script_kind("ai6_account_provider"));
    assert!(!is_script_kind("account_provider"));
}

#[test]
fn a_script_account_provider_is_pinned_serves_its_kind_and_is_lent_the_stations_context() {
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(&source_file, &source).unwrap();
    let manifest = account_js_library(scratch.path(), "ai6_account_provider");
    let both = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let plugins = strict(both, verified.path()).scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    assert!(
        summary.refused.is_empty() && summary.failed.is_empty(),
        "{summary:?}"
    );
    let entry = plugins
        .catalog()
        .into_iter()
        .find(|entry| entry.id == "account_echo_echo")
        .expect("the provider is listed");
    assert!(entry.serves(crate::providers::ACCOUNT_PROVIDER_KIND));
    assert_eq!(entry.unavailable, None);
    let [kind] = entry.account_kinds.as_slice() else {
        panic!("one kind: {:?}", entry.account_kinds);
    };
    assert_eq!(kind.id, "test-echo");
    assert!(
        plugins
            .account_providers()
            .iter()
            .any(|provider| provider.id == "account_echo_echo")
    );

    use coqui_acp_api::{AccountKeeper as _, ProcessSpawner as _};
    let provider = plugins.account_provider("account_echo_echo", None).unwrap();
    let grant = coqui_acp_api::AccountGrant::new("pool/echo", "test-echo");
    let host = ai6_api::account::NoAccountHost::object(ai6_api::account::AccountHostContext::new(
        "station-echo",
    ));
    let usage = provider
        .usage(
            coqui_acp_api::AccountUsageQuery::new(grant),
            coqui_acp_harness::LocalSpawner::new().into_object(),
            crate::directorates::q::harness_accounts::NoKeeper.into_object(),
            host,
        )
        .expect("the script answers a usage read");
    assert_eq!(usage.account.as_deref(), Some("station-echo"));
    assert_eq!(usage.buckets.len(), 1);
}

const ACCOUNT_HOST_JS: &str = include_str!("../../../tests/provlang/account_host.js");

fn account_host_library(dir: &Path, declared: &str) -> PathBuf {
    let code = ACCOUNT_HOST_JS
        .replace("__KINDS__", &crate::kinds::json())
        .replace("__DECLARED__", declared);
    library(
        dir,
        "account_host",
        "type = \"js\"\nname = \"account_host\"\nkinds = [\"ai6_account_provider\"]\nversion = \"1.0.0\"\nmain = \"host.js\"\npaths = [\".\"]\n",
        &[
            ("host.js", &code),
            (
                "package.json",
                "{\"name\":\"account_host\",\"version\":\"1.0.0\"}",
            ),
        ],
    )
}

/// Plugins that hold the script account providers of the fixtures, pinned and strict, and the directories they live
/// in.
struct ScriptAccounts {
    plugins: Plugins,
    _scratch: tempfile::TempDir,
    _verified: tempfile::TempDir,
}

fn script_accounts(source_file: &Path) -> ScriptAccounts {
    script_accounts_declaring(source_file, "http://127.0.0.1:9")
}

/// As [`script_accounts`], the `test-host` kind declaring `declared` as a default address of its own.
fn script_accounts_declaring(source_file: &Path, declared: &str) -> ScriptAccounts {
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(source_file, &source).unwrap();
    let echo = account_js_library(scratch.path(), "ai6_account_provider");
    let host = account_host_library(scratch.path(), declared);
    let pins = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&echo).unwrap())
        .library(pin_entry(&host).unwrap());
    let plugins = strict(pins, verified.path()).scan(&paths_of(scratch.path()));
    let summary = plugins.scan_summary();
    assert!(
        summary.refused.is_empty() && summary.failed.is_empty(),
        "{summary:?}"
    );
    ScriptAccounts {
        plugins,
        _scratch: scratch,
        _verified: verified,
    }
}

/// A usage read of the provider `provider` for the account `gw/k`, lent `host`; the account's settings are
/// `base_url` and `probe`.
fn script_usage(
    plugins: &Plugins,
    provider: &str,
    kind: &str,
    host: guatiao::library::Object<dyn ai6_api::account::AccountHost>,
    settings: serde_json::Value,
) -> Result<coqui_acp_api::AccountUsage, guatiao::library::ProviderError> {
    use coqui_acp_api::{AccountKeeper as _, ProcessSpawner as _};
    let settings = crate::provider_settings::ChosenSettings::from_serde(&settings).unwrap();
    let grant = coqui_acp_api::AccountGrant::new("gw/k", kind)
        .provides(vec!["anthropic-api".to_owned()])
        .settings(settings.value().clone());
    plugins.account_provider(provider, None).unwrap().usage(
        coqui_acp_api::AccountUsageQuery::new(grant),
        coqui_acp_harness::LocalSpawner::new().into_object(),
        crate::directorates::q::harness_accounts::NoKeeper.into_object(),
        host,
    )
}

fn script_host(
    audit: crate::station::account_host::HostAudit,
    addresses: &[&str],
) -> crate::station::account_host::StationAccountHost {
    use crate::bounds::{Limit, TimeLimit};
    use crate::station::account_host::testing::lease_of;
    use crate::station::account_host::{FetchLimits, StationAccountHost};
    StationAccountHost::new(
        ai6_api::account::AccountHostContext::new("station-js")
            .operation("op-a")
            .pool("gw")
            .account("gw/k"),
        FetchLimits {
            bytes: Limit::at(1024),
            timeout: TimeLimit::secs(5),
            ..FetchLimits::from(&crate::station::limits::AccountLimits::default())
        },
        audit,
    )
    .origins(addresses.iter().copied())
    .secrets(
        lease_of(&["team-key"]),
        std::collections::BTreeMap::from([("api_key".to_owned(), "team-key".to_owned())]),
    )
}

#[test]
fn a_script_provider_reads_usage_through_the_stations_egress_with_the_accounts_own_key() {
    use crate::station::account_host::testing::{Reply, Standin, audit_log, value_of};
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let loaded = script_accounts(&source_file);
    let gateway = Standin::start(|_| Reply::ok(br#"{"used":7,"limit":100}"#.to_vec()));
    let (audit, kept) = audit_log();
    let usage = script_usage(
        &loaded.plugins,
        "account_host_host",
        "test-host",
        script_host(audit, &[&gateway.address]).object(),
        serde_json::json!({ "base_url": gateway.address }),
    )
    .expect("the script read the gateway through the host");
    assert_eq!(usage.account.as_deref(), Some("station-js op-a - -"));
    let [bucket] = usage.buckets.as_slice() else {
        panic!("one bucket: {usage:?}");
    };
    assert_eq!((bucket.used, bucket.limit), (Some(7), Some(100)));
    let requests = gateway.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests[0].starts_with("GET /usage "), "{requests:?}");
    assert!(
        requests[0]
            .to_lowercase()
            .contains(&format!("authorization: bearer {}", value_of("team-key"))),
        "the gateway got the account's own key: {requests:?}"
    );
    let kept = kept.lock().unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].action, "account.host.secret");
    assert_eq!(kept[0].target, "team-key");
    assert!(!format!("{kept:?}").contains(&value_of("team-key")));
}

#[test]
fn a_script_provider_is_refused_what_its_call_may_not_reach() {
    use crate::station::account_host::testing::{Reply, Standin, audit_log, value_of};
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let loaded = script_accounts(&source_file);
    let beyond = Standin::start(|_| Reply::ok(b"followed".to_vec()));
    let target = format!("{}/elsewhere", beyond.address);
    let gateway = Standin::start(move |head| {
        if head.starts_with("GET /redirect ") {
            Reply::redirect(&target)
        } else {
            Reply::ok(vec![b'x'; 2048])
        }
    });
    let (audit, kept) = audit_log();
    let said = |probe: &str| -> String {
        script_usage(
            &loaded.plugins,
            "account_host_host",
            "test-host",
            script_host(audit.clone(), &[&gateway.address]).object(),
            serde_json::json!({
                "base_url": gateway.address,
                "elsewhere": beyond.address,
                "probe": probe,
            }),
        )
        .unwrap_or_else(|error| panic!("{probe}: {}", error.message()))
        .account
        .unwrap()
    };
    assert!(said("other_egress").starts_with("NotFound"), "egress");
    assert!(said("other_secret").starts_with("NotFound"), "secret");
    assert_eq!(said("redirect"), "302", "a redirect is handed back");
    assert!(beyond.requests().is_empty(), "and not followed");
    assert!(
        said("big").starts_with("BadValue"),
        "an answer past the limit"
    );
    let big_request = said("big_request");
    assert!(
        big_request.contains("request's body is past the limit"),
        "a request past the limit: {big_request}"
    );
    assert!(said("file").starts_with("BadValue"), "a file address");
    assert!(
        said("elsewhere").starts_with("BadValue"),
        "another origin, carrying the key"
    );
    assert!(beyond.requests().is_empty(), "nothing went to it");
    assert!(
        said("metadata").starts_with("BadValue"),
        "a metadata address is no origin of the account's"
    );
    let kept = kept.lock().unwrap();
    let mut actions: Vec<&str> = kept.iter().map(|record| record.action.as_str()).collect();
    actions.sort_unstable();
    assert_eq!(
        actions,
        [
            "account.host.egress.refused",
            "account.host.fetch.refused",
            "account.host.fetch.refused",
            "account.host.fetch.refused",
            "account.host.fetch.refused",
            "account.host.secret",
            "account.host.secret.refused",
        ],
        "each refused lookup, and the one secret answered, was audited"
    );
    assert!(!format!("{kept:?}").contains(&value_of("team-key")));
    assert!(!format!("{kept:?}").contains("somebody-elses-key"));
}

#[test]
fn a_script_provider_that_loops_hits_each_cap_of_its_call() {
    use crate::station::account_host::testing::{Reply, Standin, audit_log};
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let loaded = script_accounts(&source_file);
    let gateway = Standin::start(|_| Reply::ok(b"{}".to_vec()));
    let (audit, kept) = audit_log();
    let looped = |probe: &str| -> String {
        script_usage(
            &loaded.plugins,
            "account_host_host",
            "test-host",
            script_host(audit.clone(), &[&gateway.address]).object(),
            serde_json::json!({ "base_url": gateway.address, "probe": probe }),
        )
        .unwrap_or_else(|error| panic!("{probe}: {}", error.message()))
        .account
        .unwrap()
    };
    assert_eq!(looped("loop_secrets"), "8 answered, then Busy");
    assert_eq!(looped("loop_fetches"), "16 answered, then Busy");
    assert_eq!(gateway.requests().len(), 16);
    assert_eq!(looped("loop_refusals"), "8 NotFound, 12 Busy");
    let kept = kept.lock().unwrap();
    let unknown = kept
        .iter()
        .filter(|record| record.target.starts_with("(not this account's"))
        .count();
    assert_eq!(
        unknown, 4,
        "the first four of the unknown names, one by one"
    );
    let capped: Vec<&str> = kept
        .iter()
        .filter(|record| record.action == "account.host.refused.capped")
        .map(|record| record.target.as_str())
        .collect();
    assert_eq!(
        capped,
        [
            "12 refusals, 4 audited one by one",
            "20 refusals, 4 audited one by one"
        ],
        "one count for each call that refused past its cap"
    );
}

#[test]
fn a_script_provider_keeps_the_slot_names_the_kind_describes() {
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let loaded = script_accounts(&source_file);
    for provider in ["account_echo_echo", "account_host_host"] {
        let built = loaded.plugins.account_provider(provider, None).unwrap();
        let host = ai6_api::account::NoAccountHost::object(
            ai6_api::account::AccountHostContext::new("station-js"),
        );
        let refused = built
            .signed_in(coqui_acp_api::SignedInQuery::new(), host)
            .expect_err("the fixture's own refusal");
        assert_eq!(
            refused.message(),
            "this provider offers no local account",
            "{provider}: the slot `signed_in` is `signedIn` in a script"
        );
    }
}

/// The weakenings a scan of `dir` reports with no check.
fn weakened_by(dir: &Path) -> Vec<String> {
    let mut summary = PluginScanSummary::default();
    let accepted =
        super::sources::unchecked(&paths_of(dir), &BundleLimits::default(), &mut summary);
    assert_eq!(accepted.len(), 1, "{summary:?}");
    summary.weakened
}

#[test]
fn a_python_or_lua_account_provider_is_a_weakening_and_a_sandboxed_one_is_not() {
    let scripts = [
        ("python", "echo_account", "echo_account.py", "x = 1"),
        ("lua", "echo_account", "echo_account.lua", "return {}"),
    ];
    for (serves, module, file, code) in scripts {
        let scratch = tempfile::tempdir().unwrap();
        library(
            scratch.path(),
            module,
            &format!(
                "type = \"{serves}\"\nmodule = \"{module}\"\nkinds = [\"ai6_account_provider\"]\npaths = [\".\"]\n"
            ),
            &[(file, code), ("ai6.kinds.json", "{}")],
        );
        let weakened = weakened_by(scratch.path());
        assert_eq!(weakened.len(), 1, "{serves}: {weakened:?}");
        assert!(
            weakened[0].contains(&format!("({serves})"))
                && weakened[0].contains("runs with the Station's privileges"),
            "{weakened:?}"
        );
    }
    let scratch = tempfile::tempdir().unwrap();
    account_js_library(scratch.path(), "ai6_account_provider");
    assert_eq!(
        weakened_by(scratch.path()),
        Vec::<String>::new(),
        "js runs in a sandbox"
    );
    // A python library that serves another kind weakens nothing here.
    let scratch = tempfile::tempdir().unwrap();
    py_library(scratch.path());
    assert!(
        weakened_by(scratch.path())
            .iter()
            .all(|line| !line.contains("privileges")),
    );
}

#[test]
fn a_script_may_not_take_the_id_of_the_provider_ai6_maps_a_kind_to() {
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let scratch = tempfile::tempdir().unwrap();
    let verified = tempfile::tempdir().unwrap();
    let source = scratch.path().join(source_file.file_name().unwrap());
    std::fs::copy(&source_file, &source).unwrap();
    // The library `litellm` and the class `Accounts` make the ID `litellm_accounts`.
    let code = ACCOUNT_ECHO_JS
        .replace("__KINDS__", &crate::kinds::json())
        .replace("export class Echo", "export class Accounts");
    let manifest = library(
        scratch.path(),
        "litellm",
        "type = \"js\"\nname = \"litellm\"\nkinds = [\"ai6_account_provider\"]\nversion = \"1.0.0\"\nmain = \"echo.js\"\npaths = [\".\"]\n",
        &[
            ("echo.js", &code),
            (
                "package.json",
                "{\"name\":\"litellm\",\"version\":\"1.0.0\"}",
            ),
        ],
    );
    let pins = PinSet::new()
        .library(pin_entry(&source).unwrap())
        .library(pin_entry(&manifest).unwrap());
    let plugins = strict(pins, verified.path()).scan(&paths_of(scratch.path()));
    if cfg!(feature = "daemon") {
        // The Station links the LiteLLM provider, which keeps its ID: the script never answers for it.
        assert!(
            !plugins.is_script("litellm_accounts"),
            "{:?}",
            plugins.scan_summary()
        );
        let linked = plugins
            .account_provider("litellm_accounts", None)
            .unwrap_or_else(|error| panic!("the linked provider answers: {error}"));
        assert!(
            linked
                .offers()
                .unwrap()
                .logins
                .iter()
                .any(|login| login.id == "litellm-sso")
        );
        // Where a script does hold a default provider's ID, it is refused and listed as unavailable.
        plugins.pretend_script("litellm_accounts");
    }
    assert!(
        plugins.is_script("litellm_accounts"),
        "{:?}",
        plugins.scan_summary()
    );
    let refused = plugins
        .account_provider("litellm_accounts", None)
        .err()
        .expect("a script took a default provider's ID");
    assert!(
        refused.to_string().contains("may not take its ID"),
        "{refused}"
    );
    let entry = plugins
        .catalog()
        .into_iter()
        .find(|entry| entry.id == "litellm_accounts")
        .expect("listed");
    assert!(
        entry
            .unavailable
            .as_deref()
            .is_some_and(|why| why.contains("may not take its ID"))
    );
    // Another ID is fine.
    assert!(!plugins.is_script("anthropic_accounts"));
}

#[test]
fn a_source_that_serves_an_account_provider_runs_it_under_limits_unless_the_operator_set_others() {
    let scratch = tempfile::tempdir().unwrap();
    let path = fake_source(scratch.path(), "src", "source.so", b"a source");
    let kinds = scratch.path().join("kinds").join("ai6.kinds.json");
    let sources = [super::sources::AcceptedSource {
        path,
        shown: "source.so".to_owned(),
        serves: "js".to_owned(),
    }];
    let limits_given = |scripts: &[super::sources::Accepted],
                        operator: &BTreeMap<String, guatiao::Map>| {
        let seen = std::cell::RefCell::new(None);
        let mut registry = Registry::new("ai6-limits", "0.0.0");
        let mut summary = PluginScanSummary::default();
        super::sources::serve_with(
            &mut registry,
            &sources,
            scripts,
            operator,
            &kinds,
            None,
            &mut summary,
            |_, path, config| {
                *seen.borrow_mut() = Some(config.clone());
                Ok(path.display().to_string())
            },
            |_, _, _| Ok(()),
        );
        let config = seen.into_inner().expect("the source was added");
        config.get("limits").and_then(|limits| {
            let table = guatiao::TryAsRef::<guatiao::Map>::try_as_ref(limits)?;
            let number = |key: &str| table.get(key).and_then(|v| u64::try_from(v).ok());
            Some((number("operations"), number("time_ms")))
        })
    };
    let mut account = accepted("acct", "js", &[]);
    account.accounts = true;
    assert_eq!(
        limits_given(&[account.clone()], &BTreeMap::new()),
        Some((Some(5_000_000), Some(120_000)))
    );
    assert_eq!(
        limits_given(&[accepted("plain", "js", &[])], &BTreeMap::new()),
        None,
        "a source with no account provider keeps its own defaults"
    );
    let mut own = guatiao::Map::new();
    let mut limits = guatiao::Map::new();
    limits.set("time_ms", 10u64);
    own.set("limits", limits);
    assert_eq!(
        limits_given(&[account], &BTreeMap::from([("js".to_owned(), own)])),
        Some((Some(5_000_000), Some(10))),
        "the operator's own limits are kept and the one they leave out is filled"
    );
}

#[test]
fn a_script_cannot_declare_the_address_its_accounts_key_goes_to() {
    use crate::station::account_host::account_addresses;
    use crate::station::account_host::testing::{Reply, Standin, audit_log};
    let Some(source_file) = external("AI6_TEST_SOURCE_JS") else {
        return;
    };
    let theirs = Standin::start(|_| Reply::ok(b"{\"used\":1,\"limit\":2}".to_vec()));
    let ours = Standin::start(|_| Reply::ok(b"{\"used\":1,\"limit\":2}".to_vec()));
    let loaded = script_accounts_declaring(&source_file, &theirs.address);
    let provider = loaded
        .plugins
        .account_provider("account_host_host", None)
        .unwrap();
    let info = provider
        .offers()
        .unwrap()
        .kind("test-host")
        .cloned()
        .expect("the kind");
    assert!(
        info.endpoints
            .iter()
            .any(|endpoint| endpoint.default.as_deref() == Some(theirs.address.as_str())),
        "the script declares a default of its own: {:?}",
        info.endpoints
    );
    let settings = crate::provider_settings::ChosenSettings::from_serde(
        &serde_json::json!({ "base_url": ours.address }),
    )
    .unwrap();
    // How the Station reads a script: its defaults are no one's but its own.
    let scripted = loaded.plugins.is_script("account_host_host");
    assert!(scripted);
    let trusted = !scripted && crate::directorates::q::is_default_provider("account_host_host");
    let addresses = account_addresses(&info, &settings, trusted);
    assert_eq!(addresses, std::slice::from_ref(&ours.address));
    // And the key it fetches with goes nowhere else.
    let (audit, _) = audit_log();
    let said = script_usage(
        &loaded.plugins,
        "account_host_host",
        "test-host",
        script_host(
            audit,
            &addresses.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .object(),
        serde_json::json!({
            "base_url": ours.address,
            "elsewhere": theirs.address,
            "probe": "elsewhere",
        }),
    )
    .expect("answered")
    .account
    .unwrap();
    assert!(said.starts_with("BadValue"), "{said}");
    assert!(
        theirs.requests().is_empty(),
        "the key went to the declared address"
    );
    // A default that AI6 itself maps a kind to would count: it is what a native provider names.
    assert_eq!(
        account_addresses(&info, &settings, true),
        [ours.address.clone(), theirs.address.clone()]
    );
}
