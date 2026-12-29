"""Tests of building from the deps mirror with no network: `crates.py offline`, and `build.py deps subset`
for a mirror of one package's crates. python3 -m unittest discover tools/sdk."""

import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
import crates  # noqa: E402

CHECKSUM = "ab" * 32
LIB = b"pub fn answer() -> u32 { 42 }\n"
MANIFEST = b'[package]\nname = "dep"\nversion = "1.0.0"\nedition = "2021"\n'


def cargo_lock(checksum: str = CHECKSUM, version: str = "1.0.0") -> str:
    return (
        "version = 4\n\n"
        f'[[package]]\nname = "dep"\nversion = "{version}"\n'
        'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        f'checksum = "{checksum}"\n\n'
        '[[package]]\nname = "app"\nversion = "0.1.0"\ndependencies = [\n "dep",\n]\n'
    )


def mirror(root: Path, version: str = "1.0.0", checksum: str = CHECKSUM) -> Path:
    """A deps checkout whose crates/ holds the one package of cargo_lock()."""
    package = root / "crates" / f"dep-{version}"
    (package / "src").mkdir(parents=True)
    manifest = MANIFEST.replace(b"1.0.0", version.encode())
    (package / "Cargo.toml").write_bytes(manifest)
    (package / "src" / "lib.rs").write_bytes(LIB)
    files = {"Cargo.toml": manifest, "src/lib.rs": LIB}
    sums = {"package": checksum, "files": {n: hashlib.sha256(d).hexdigest() for n, d in files.items()}}
    (package / ".cargo-checksum.json").write_text(json.dumps(sums), encoding="utf-8")
    return root


def run_offline(deps: Path, home: Path, mode: str, lock: Path, dry_run: bool = False) -> tuple[str, str]:
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        crates.offline(deps, crates.read_lock(lock), home, mode, dry_run)
    return out.getvalue(), err.getvalue()


class Offline(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)
        self.lock = self.tmp / "Cargo.lock"
        self.lock.write_text(cargo_lock(), encoding="utf-8")
        self.deps = mirror(self.tmp / "deps")
        self.home = self.tmp / "cargo-home"
        self.config = self.home / "config.toml"

    def stale(self):
        """The mirror holds an older version than Cargo.lock names."""
        shutil.rmtree(self.deps / "crates")
        mirror(self.deps, version="0.9.0")

    def test_a_covering_mirror_gets_a_config_in_the_cargo_home(self):
        out, err = run_offline(self.deps, self.home, "auto", self.lock)
        text = self.config.read_text(encoding="utf-8")
        self.assertTrue(text.startswith(crates.CONFIG_MARK))
        self.assertIn("offline = true", text)
        self.assertIn((self.deps / "crates").resolve().as_posix(), text)
        self.assertIn("cargo builds from", out)
        self.assertEqual(err, "")

    def test_auto_with_a_stale_mirror_writes_nothing_and_says_what_to_run(self):
        self.stale()
        out, err = run_offline(self.deps, self.home, "auto", self.lock)
        self.assertFalse(self.config.exists())
        self.assertIn("Rerun tools/sdk/bootstrap", err)
        self.assertIn("AI6_OFFLINE=off", err)
        self.assertIn("cargo uses the network", err)

    def test_auto_with_a_missing_mirror_says_so(self):
        out, err = run_offline(self.tmp / "nowhere", self.home, "auto", self.lock)
        self.assertFalse(self.config.exists())
        self.assertIn("is not there", err)

    def test_auto_removes_a_config_it_wrote_when_the_mirror_goes_stale(self):
        run_offline(self.deps, self.home, "auto", self.lock)
        self.assertTrue(self.config.exists())
        self.stale()
        run_offline(self.deps, self.home, "auto", self.lock)
        self.assertFalse(self.config.exists())

    def test_on_with_a_stale_mirror_is_an_error(self):
        self.stale()
        with self.assertRaises(crates.Problem) as caught:
            run_offline(self.deps, self.home, "on", self.lock)
        self.assertIn("AI6_OFFLINE=on", str(caught.exception))
        self.assertIn("Rerun tools/sdk/bootstrap", str(caught.exception))
        self.assertFalse(self.config.exists())

    def test_off_removes_a_config_it_wrote_and_writes_none(self):
        run_offline(self.deps, self.home, "auto", self.lock)
        out, _ = run_offline(self.deps, self.home, "off", self.lock)
        self.assertFalse(self.config.exists())
        self.assertIn("cargo uses the network", out)

    def test_off_leaves_a_config_it_did_not_write(self):
        self.home.mkdir()
        self.config.write_text("[net]\nretry = 9\n", encoding="utf-8")
        run_offline(self.deps, self.home, "off", self.lock)
        self.assertEqual(self.config.read_text(encoding="utf-8"), "[net]\nretry = 9\n")

    def test_another_config_is_never_replaced(self):
        self.home.mkdir()
        self.config.write_text("[net]\nretry = 9\n", encoding="utf-8")
        _, err = run_offline(self.deps, self.home, "auto", self.lock)
        self.assertIn("is not one this command wrote", err)
        self.assertEqual(self.config.read_text(encoding="utf-8"), "[net]\nretry = 9\n")
        with self.assertRaises(crates.Problem):
            run_offline(self.deps, self.home, "on", self.lock)

    def test_a_dry_run_writes_and_removes_nothing(self):
        run_offline(self.deps, self.home, "auto", self.lock, dry_run=True)
        self.assertFalse(self.home.exists())
        run_offline(self.deps, self.home, "auto", self.lock)
        self.stale()
        run_offline(self.deps, self.home, "off", self.lock, dry_run=True)
        self.assertTrue(self.config.exists())

    def test_a_mode_that_is_none_of_the_three_is_refused(self):
        with self.assertRaises(crates.Problem):
            run_offline(self.deps, self.home, "sometimes", self.lock)

    def command(self, *extra: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess:
        environ = {k: v for k, v in os.environ.items() if not k.startswith("AI6_")}
        environ.update(env or {})
        return subprocess.run(
            [sys.executable, str(HERE / "crates.py"), "offline", "--cargo-lock", str(self.lock), *extra],
            capture_output=True, text=True, env=environ, check=False,
        )  # fmt: skip

    def test_the_command_takes_its_mode_and_its_mirror_from_the_environment(self):
        done = self.command("--cargo-home", str(self.home), env={"AI6_SDK_DEPS": str(self.deps)})
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertTrue(self.config.exists())
        self.stale()
        done = self.command(
            "--cargo-home", str(self.home), env={"AI6_SDK_DEPS": str(self.deps), "AI6_OFFLINE": "on"}
        )
        self.assertEqual(done.returncode, 1)
        self.assertIn("AI6_OFFLINE=on", done.stderr)

    def test_the_command_needs_a_cargo_home(self):
        done = self.command(str(self.deps))
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("--cargo-home", done.stderr)


@unittest.skipUnless(shutil.which("cargo"), "no cargo")
class OfflineBuild(unittest.TestCase):
    """cargo resolves and builds from the generated config on a tree that has never been online."""

    def project(self, tmp: Path) -> Path:
        project = tmp / "app"
        (project / "src").mkdir(parents=True)
        (project / "Cargo.toml").write_text(
            '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\ndep = "=1.0.0"\n',
            encoding="utf-8",
        )
        (project / "src" / "main.rs").write_text("fn main() { println!(\"{}\", dep::answer()); }\n", encoding="utf-8")
        (project / "Cargo.lock").write_text(cargo_lock(), encoding="utf-8")
        return project

    def build(self, project: Path, home: Path, target: Path, offline_env: bool) -> subprocess.CompletedProcess:
        env = {k: v for k, v in os.environ.items() if k != "CARGO_NET_OFFLINE"}
        env.update({"CARGO_HOME": str(home), "CARGO_TARGET_DIR": str(target)})
        env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
        if offline_env:
            # Only the control needs this; the generated config sets [net] offline itself.
            env["CARGO_NET_OFFLINE"] = "true"
        return subprocess.run(
            ["cargo", "run", "--locked", "--quiet"],
            cwd=project, env=env, capture_output=True, text=True, check=False,
        )  # fmt: skip

    def test_cargo_builds_from_the_mirror_and_not_without_it(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = self.project(root)
            lock = root / "Cargo.lock"
            lock.write_text(cargo_lock(), encoding="utf-8")
            plain = root / "plain-home"
            plain.mkdir()
            # The control: a cargo home with no replacement cannot find the package with no network.
            control = self.build(project, plain, root / "t0", True)
            self.assertNotEqual(control.returncode, 0, control.stdout)
            home = root / "home"
            run_offline(mirror(root / "deps"), home, "auto", lock)
            built = self.build(project, home, root / "t1", False)
            self.assertEqual(built.returncode, 0, built.stderr)
            self.assertEqual(built.stdout.strip(), "42")


@unittest.skipUnless(shutil.which("cargo"), "no cargo")
class SubsetBuild(unittest.TestCase):
    """`build.py deps subset` builds one package from a mirror that holds only the crates it reaches."""

    def setUp(self):
        environ = dict(os.environ)
        crates.load_dotenv(environ=environ)
        deps = environ.get("AI6_SDK_DEPS")
        if not deps or not (Path(deps) / "crates").is_dir():
            self.skipTest("no deps checkout: set AI6_SDK_DEPS, in the environment or in .env")
        self.deps = Path(deps).resolve()
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name).resolve()
        self.addCleanup(self._tmp.cleanup)
        # An empty cargo home: what builds here comes from the mirror a config names.
        self.home = self.tmp / "cargo-home"
        self.home.mkdir()
        self.env = {k: v for k, v in environ.items() if k != "CARGO_NET_OFFLINE"}
        self.env.update({"CARGO_HOME": str(self.home), "CARGO_TARGET_DIR": str(self.tmp / "target")})
        self.env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))

    def run_in(self, cwd: Path, *command: str) -> subprocess.CompletedProcess:
        return subprocess.run(command, cwd=cwd, env=self.env, capture_output=True, text=True, check=False)

    def subset(self, deps: Path, out: Path) -> str:
        done = self.run_in(
            ROOT, sys.executable, str(ROOT / "tools" / "build.py"), "--root", str(ROOT),
            "deps", "subset", "ai6-diptel", "--deps", str(deps), "--out", str(out),
        )  # fmt: skip
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def test_subset_workspace_builds_from_a_subset_mirror(self):
        # The limited mirror is what a subset of the whole checkout holds.
        self.subset(self.deps, self.tmp / "whole")
        limited = self.tmp / "limited"
        shutil.copytree(self.tmp / "whole" / ".subset" / "crates", limited / "crates")
        self.assertEqual(list((limited / "crates").glob("agent-client-protocol*")), [])

        # The control: the repository's own workspace does not resolve from it, whatever -p would say.
        config = self.tmp / "limited.toml"
        lock = crates.read_lock(ROOT / "Cargo.lock")
        config.write_text(crates.config_text(lock, limited / "crates"), encoding="utf-8")
        whole = self.run_in(
            ROOT, "cargo", "--config", str(config), "metadata", "--locked", "--offline", "--format-version", "1"
        )
        self.assertNotEqual(whole.returncode, 0, "the limited mirror covers the whole workspace")
        self.assertIn("no matching package named", whole.stderr)

        line = ["cargo", "--config", ".subset/config.toml", "build", "--locked", "--offline", "-p", "ai6-diptel"]
        self.assertIn(" ".join(line), self.subset(limited, self.tmp / "one"))
        built = self.run_in(self.tmp / "one", *line)
        self.assertEqual(built.returncode, 0, built.stderr)

    def test_subset_runs_where_the_cargo_home_already_replaces_the_sources(self):
        # A shell that sourced env.sh: its cargo home holds what `crates.py offline` wrote for the whole mirror.
        lock = crates.read_lock(ROOT / "Cargo.lock")
        (self.home / "config.toml").write_text(crates.config_text(lock, self.deps / "crates"), encoding="utf-8")
        self.subset(self.deps, self.tmp / "one")


if __name__ == "__main__":
    unittest.main()
