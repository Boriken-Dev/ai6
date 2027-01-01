# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `foldDiff` and `TextDiff.same` (`package:caney_core/diff.dart`): which lines of a difference are shown and which runs are folded, and
  whether anything differs.
- `SearchWords`, `inGroups` and `foldForSearch` (`package:caney_core/search.dart`): what the command palette and the table filters search by, and the order their answers come in.
- `Chord` and `chordLabel` (`package:caney_core/chords.dart`): a key chord as text, the same rules a shortcut table uses to read and show one. `Mod` is command when `apple` is set and control otherwise.
