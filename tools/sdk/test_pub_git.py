"""Tests of check_lock's pub-git/list check: python3 -m unittest discover tools/sdk."""

import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import check_lock  # noqa: E402

A = "a" * 40
B = "b" * 40
URL = "https://github.com/Boriken-Dev/caney.git"
LOCK = f"""packages:
  caney:
    dependency: "direct main"
    description:
      path: "."
      ref: "{A}"
      resolved-ref: "{A}"
      url: "{URL}"
    source: git
    version: "0.1.0"
  crypto:
    dependency: "direct main"
    description:
      name: crypto
      url: "https://pub.dev"
    source: hosted
    version: "3.0.0"
"""


class PubGitList(unittest.TestCase):
    def errors(self, listed: str) -> list[str]:
        return check_lock.pub_git_errors(check_lock.locked_packages(LOCK), listed)

    def test_the_locked_git_packages_are_no_error(self) -> None:
        self.assertEqual(self.errors(f"# a comment\n\n{URL} {A}\n"), [])

    def test_another_revision_is_refused_both_ways(self) -> None:
        errors = self.errors(f"{URL} {B}\n")
        self.assertEqual(len(errors), 2)
        self.assertIn(A, errors[0])
        self.assertIn(B, errors[1])

    def test_an_absent_list_names_every_package(self) -> None:
        self.assertEqual(self.errors(""), [f"pub-git/list lacks {URL} {A}"])


if __name__ == "__main__":
    unittest.main()
