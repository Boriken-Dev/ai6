"""Both bootstraps compare Flutter's web SDK with the lock before they unpack it, and check_lock wants the line."""

from __future__ import annotations

import hashlib
import io
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import check_lock  # noqa: E402

URL = "https://example.invalid/releases/download/web-sdk-1/flutter-web-sdk.zip"
VERSION, ENGINE, WEB_ENGINE, DART = "3.0.0-1.0.pre-1", "e" * 40, "f" * 40, "3.0.0-1.0.dev"
REPORT = (
    '{{"frameworkVersion": "{0}", "engineRevision": "{1}", "dartSdkVersion": "{2}"}}'.format(VERSION, WEB_ENGINE, DART)
)
# A Flutter that notes how it was called and whether the web SDK was in its cache by then.
FLUTTER_SH = f"""#!/bin/sh
mkdir -p bin/cache
printf '%s\\n' '{REPORT}' | tr ',' '\\n' >bin/cache/flutter.version.json
printf '%s' {ENGINE} >bin/cache/engine.stamp
there=no
[ -e bin/cache/flutter_web_sdk/libraries.json ] && there=yes
printf '%s web=%s\\n' "$*" "$there" >>bin/cache/calls
"""
FLUTTER_BAT = f"""@echo off
setlocal
set root=%~dp0..
if not exist "%root%\\bin\\cache" mkdir "%root%\\bin\\cache"
>"%root%\\bin\\cache\\flutter.version.json" echo {REPORT}
>"%root%\\bin\\cache\\engine.stamp" echo {ENGINE}
set there=no
if exist "%root%\\bin\\cache\\flutter_web_sdk\\libraries.json" set there=yes
>>"%root%\\bin\\cache\\calls" echo %* web=%there%
"""


def archive(text: str) -> bytes:
    held = io.BytesIO()
    with zipfile.ZipFile(held, "w") as zipped:
        zipped.writestr("libraries.json", text)
        zipped.writestr("lib/ui/ui.dart", "library ui;")
    return held.getvalue()


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def commit(path: Path) -> str:
    def git(*args: str) -> str:
        named = ["-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "core.autocrlf=false"]
        done = subprocess.run(["git", "-C", str(path), *named, *args], capture_output=True, text=True, check=True)
        return done.stdout.strip()

    git("init", "-q")
    git("add", "-A")
    git("commit", "-q", "--allow-empty", "-m", "one")
    return git("rev-parse", "HEAD")


class Bootstrap:
    """What the cases share; the two classes below say which script runs."""

    script: str
    command: list[str]

    def setUp(self):
        held = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(held.cleanup)
        # A path with no short (8.3) name in it: the scripts compare paths as text.
        self.tmp = Path(held.name).resolve()
        self.prefix = self.tmp / "sdk"
        self.tools = self.tmp / "tools" / "sdk"
        self.tools.mkdir(parents=True)
        for name in (self.script, "crates.py"):
            shutil.copy(HERE / name, self.tools / name)
        (self.tmp / "Cargo.lock").write_text("version = 4\n", encoding="utf-8")
        self.good = archive("{}")
        self.flutter = self.tmp / "flutter-source"
        (self.flutter / "bin" / "internal").mkdir(parents=True)
        (self.flutter / "bin" / "flutter").write_bytes(FLUTTER_SH.encode())
        (self.flutter / "bin" / "flutter").chmod(0o755)
        (self.flutter / "bin" / "flutter.bat").write_bytes(FLUTTER_BAT.replace("\n", "\r\n").encode())
        (self.flutter / "bin" / "internal" / "flutter_web_sdk.version").write_text(URL + "\n", encoding="utf-8")
        self.flutter_rev = commit(self.flutter)
        # deps is here already, so nothing is fetched for it.
        deps = self.tmp / "deps-source"
        deps.mkdir()
        self.deps_rev = commit(deps)
        (self.prefix / "deps").mkdir(parents=True)
        shutil.move(str(deps), str(self.prefix / "deps" / self.deps_rev[:12]))
        (self.prefix / "pub-cache" / self.deps_rev[:12] / "hosted").mkdir(parents=True)
        self.cache = self.prefix / "flutter" / self.flutter_rev[:12] / "bin" / "cache"
        self.kept = self.prefix / "dl" / "flutter-web-sdk-1" / "flutter-web-sdk.zip"
        self.lock(digest(self.good))

    def lock(self, sha256: str, url: str = URL) -> None:
        rows = [
            f"app flutter {self.flutter_rev} any - https://example.invalid/flutter.git",
            f"app flutter-version {VERSION} any - -",
            f"app flutter-engine {ENGINE} any - -",
            f"app flutter-web-engine {WEB_ENGINE} any - -",
            f"app dart {DART} any - -",
            f"app flutter-web-sdk 1 any {sha256} {url}",
            f"app deps {self.deps_rev} any - https://example.invalid/deps.git",
            # What bootstrap.ps1 looks for as it writes the env files.
            "core rustup-init 1 any - -",
            "core llvm 1 any - -",
            "docs mkdocs 1 any - -",
            "test node 1 any - -",
        ]
        (self.tools / "sdk.lock").write_bytes(("\n".join(rows) + "\n").encode())

    def keep(self, data: bytes) -> None:
        """The archive where a download is kept, so that no case needs the network."""
        self.kept.parent.mkdir(parents=True, exist_ok=True)
        self.kept.write_bytes(data)

    def run_script(self, *extra: str) -> subprocess.CompletedProcess:
        # PowerShell 7's module path hides the modules of the Windows PowerShell started here.
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith(("AI6_", "FLUTTER", "PUB_", "PSMODULEPATH"))}
        env.update({"AI6_SDK_FLUTTER_URL": str(self.flutter), "AI6_OFFLINE": "off"})
        return subprocess.run(
            [*self.command, str(self.tools / self.script), "--groups", "app", "--prefix", str(self.prefix), *extra],
            capture_output=True, text=True, env=env, stdin=subprocess.DEVNULL, check=False, timeout=120,
        )  # fmt: skip

    def calls(self) -> str:
        path = self.cache / "calls"
        return path.read_text(encoding="utf-8") if path.exists() else ""

    def test_the_archive_the_lock_names_is_in_the_cache_before_flutter_precaches(self):
        self.keep(self.good)
        done = self.run_script()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual((self.cache / "flutter_web_sdk" / "libraries.json").read_text(), "{}")
        # What Flutter compares with the commit's address to know that it has this web SDK.
        self.assertEqual((self.cache / "flutter_web_sdk.stamp").read_text(), URL)
        self.assertRegex(self.calls(), r"precache .*--web web=yes")
        self.assertEqual(self.run_script("--check").returncode, 0)

    def test_a_changed_archive_stops_with_both_digests_and_is_not_unpacked(self):
        changed = archive('{"changed": true}')
        self.keep(changed)
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertIn(digest(self.good), done.stderr)
        self.assertIn(digest(changed), done.stderr)
        self.assertFalse(self.kept.exists(), "a refused archive was kept")
        self.assertFalse((self.cache / "flutter_web_sdk").exists(), "a refused archive was unpacked")
        self.assertNotIn("precache", self.calls())

    def test_a_flutter_that_names_another_web_sdk_than_the_lock_is_refused(self):
        self.keep(self.good)
        self.lock(digest(self.good), URL.replace("web-sdk-1", "web-sdk-2"))
        done = self.run_script()
        self.assertNotEqual(done.returncode, 0, done.stdout)
        self.assertIn("web-sdk-1", done.stderr)
        self.assertIn("web-sdk-2", done.stderr)
        self.assertNotIn("precache", self.calls())

    def test_an_installed_flutter_gets_the_web_sdk_a_changed_line_names(self):
        self.keep(self.good)
        self.assertEqual(self.run_script().returncode, 0)
        newer = archive('{"newer": true}')
        self.lock(digest(newer))
        self.assertNotEqual(self.run_script("--check").returncode, 0)
        self.keep(newer)
        done = self.run_script()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual((self.cache / "flutter_web_sdk" / "libraries.json").read_text(), '{"newer": true}')


@unittest.skipIf(os.name == "nt" or not shutil.which("unzip"), "bootstrap.sh is for Linux and macOS, with unzip")
class Shell(Bootstrap, unittest.TestCase):
    script = "bootstrap.sh"
    command = ["sh"]


@unittest.skipUnless(os.name == "nt", "bootstrap.ps1 is for Windows")
class PowerShell(Bootstrap, unittest.TestCase):
    script = "bootstrap.ps1"
    command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]


class CheckLock(unittest.TestCase):
    def errors(self, row: str) -> list[str]:
        with tempfile.TemporaryDirectory() as tmp:
            lock = Path(tmp) / "sdk.lock"
            lock.write_bytes(row.encode())
            checker = check_lock.Checker(lock)
            checker.parse()
            checker.check_web_sdk()
            return checker.errors

    def test_the_line_with_its_digest_is_wanted(self):
        self.assertEqual(self.errors(f"app flutter-web-sdk 1 any {'a' * 64} {URL}\n"), [])
        self.assertIn("expected one line for app flutter-web-sdk", self.errors("")[0])
        self.assertTrue(any("needs the SHA-256" in e for e in self.errors(f"app flutter-web-sdk 1 any - {URL}\n")))
        self.assertTrue(any("needs the SHA-256" in e for e in self.errors(f"app flutter-web-sdk 1 any {'a' * 64} -\n")))


if __name__ == "__main__":
    unittest.main()
