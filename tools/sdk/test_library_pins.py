"""Tests of check_lock's library pin check: python3 -m unittest discover tools/sdk."""

import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import check_lock  # noqa: E402

A = "a" * 40
B = "b" * 40


def pubspec(rev: str) -> str:
    return f"  guatiao:\n    git:\n      url: https://github.com/Boriken-Dev/guatiao.git\n      ref: {rev}\n      path: x\n"


def cargo(rev: str) -> str:
    return f'guatiao = {{ git = "https://github.com/Boriken-Dev/guatiao", rev = "{rev}" }}\n'


class LibraryPins(unittest.TestCase):
    def test_one_revision_is_no_error(self) -> None:
        self.assertEqual(check_lock.library_pin_errors(pubspec(A), cargo(A), ""), [])

    def test_a_difference_is_refused_and_names_both_revisions(self) -> None:
        errors = check_lock.library_pin_errors(pubspec(A), cargo(B), "")
        self.assertEqual(len(errors), 1)
        self.assertIn(A, errors[0])
        self.assertIn(B, errors[0])

    def test_a_named_difference_is_allowed_for_exactly_that_pair(self) -> None:
        allowed = f"Boriken-Dev/guatiao {A} {B}\n"
        self.assertEqual(check_lock.library_pin_errors(pubspec(A), cargo(B), allowed), [])
        self.assertEqual(len(check_lock.library_pin_errors(pubspec(A), cargo("c" * 40), allowed)), 1)

    def test_a_line_whose_pins_now_agree_is_stale(self) -> None:
        errors = check_lock.library_pin_errors(pubspec(A), cargo(A), f"Boriken-Dev/guatiao {A} {B}\n")
        self.assertEqual(len(errors), 1)
        self.assertIn("remove the line", errors[0])

    def test_the_repository_agrees_with_its_list(self) -> None:
        errors = check_lock.library_pin_errors(
            check_lock.PUBSPEC.read_text(encoding="utf-8"),
            (check_lock.ROOT / "Cargo.toml").read_text(encoding="utf-8"),
            check_lock.LIBRARY_PINS.read_text(encoding="utf-8"),
        )
        self.assertEqual(errors, [])


if __name__ == "__main__":
    unittest.main()
