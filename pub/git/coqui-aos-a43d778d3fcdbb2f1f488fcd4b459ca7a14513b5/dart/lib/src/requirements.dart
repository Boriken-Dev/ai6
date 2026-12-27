/// The lines of a Python requirements file as pip reads them, and the grammar a line must match.
/// Everything that looks at a requirements file reads it through [requirementLines] and
/// [_splitOptions], so no two answers about one file come from two readings of it.
library;

import 'error.dart';
import 'names.dart';
import 'text.dart';

/// The endings pip takes for an archive's, so that `tool.whl` and `tool==1+a.zip` are files.
const List<String> _archives = [
  '.whl',
  '.zip',
  '.tar',
  '.tgz',
  '.tbz',
  '.txz',
  '.tlz',
  '.tar.gz',
  '.tar.bz2',
  '.tar.xz',
  '.tar.lz',
  '.tar.lzma',
];

// One token each, matched where the last one ended: no pattern here can backtrack over its input.
final RegExp _blank = RegExp(r'[ \t]*');
final RegExp _name = RegExp(r'[A-Za-z0-9][A-Za-z0-9._-]*');
final RegExp _operator = RegExp(r'===|~=|==|!=|<=|>=|<|>');
final RegExp _version = RegExp(r'[A-Za-z0-9._*+!-]+');
final RegExp _word = RegExp(r'[A-Za-z_][A-Za-z0-9_.]*');
// A marker's string holds any character but its own quotation mark, as pip's parser reads it.
final RegExp _text = RegExp('\'[^\']*\'|"[^"]*"');
final RegExp _hash = RegExp(r'^[A-Za-z0-9]+:.+$');
final RegExp _lockHash = RegExp(r'^sha256:[0-9A-Fa-f]{64}$');
// The only form of variable pip expands.
final RegExp _variable = RegExp(r'\$\{[A-Z0-9_]+\}');
final RegExp _lineEnd = RegExp('\r\n|[\n\r\v\f\x1c-\x1e\x85\u2028\u2029]');
final RegExp _blanks = RegExp(r'[ \t]');
final RegExp _separators = RegExp(r'[-_.]+');

/// One requirement of a file: its name normalized as PEP 503 does, its version clauses, and its
/// hashes as `algorithm:digest`.
typedef _Requirement = ({
  String name,
  List<(String operator, String version)> clauses,
  List<String> hashes,
});

/// Why a line is no requirement, in words that hold none of its text.
class _Refusal implements Exception {
  const _Refusal(this.why);

  final String why;
}

/// The token of [text] at [at], empty for none.
String _token(RegExp pattern, String text, int at) =>
    pattern.matchAsPrefix(text, at)?[0] ?? '';

int _skipBlank(String text, int at) => at + _token(_blank, text, at).length;

/// Whether [text] has [char] at [at].
bool _has(String text, int at, String char) =>
    at < text.length && text[at] == char;

/// White space as Python's `str.isspace` has it.
bool _isSpace(int code) => isWhiteSpace(code) || (code >= 0x1c && code <= 0x1f);

/// The lines of [text], ended where Python's `str.splitlines` ends them.
Iterable<String> _splitLines(String text) sync* {
  var start = 0;
  for (final end in _lineEnd.allMatches(text)) {
    yield text.substring(start, end.start);
    start = end.end;
  }
  if (start < text.length) yield text.substring(start);
}

String _withoutComment(String line) {
  var at = line.indexOf('#');
  while (at > 0 && !_isSpace(line.codeUnitAt(at - 1))) {
    at = line.indexOf('#', at + 1);
  }
  return trimBy(at == -1 ? line : line.substring(0, at), _isSpace);
}

/// Each line pip acts on, with the number of the line it starts on.
///
/// A line ends at every boundary `str.splitlines` knows. One that ends in a backslash continues
/// in the next, unless it is only a comment. A comment starts at a `#` that opens the line or
/// follows white space. What is left is trimmed, and a line with nothing left is dropped. A
/// byte-order mark that opens the text is dropped first, as pip drops it.
List<(int number, String line)> requirementLines(String text) {
  if (text.startsWith('\ufeff')) text = text.substring(1);
  final found = <(int, String)>[];
  var held = <String>[];
  var first = 0;
  var number = 0;
  void keep() {
    final line = _withoutComment(held.join());
    if (line != '') found.add((first, line));
    held = [];
  }

  for (final line in _splitLines(text)) {
    number += 1;
    final comment = trimBy(line, _isSpace).startsWith('#');
    if (held.isEmpty) first = number;
    if (line.endsWith('\\') && !comment) {
      held.add(line.substring(0, line.length - 1));
      continue;
    }
    // White space before a comment line keeps its `#` a comment once joined.
    held.add(comment ? ' $line' : line);
    keep();
  }
  if (held.isNotEmpty) keep();
  return found;
}

/// A line's requirement and its options, which start at the first `-` that opens the line or
/// follows a space: pip looks no further than that, not even for a quotation mark.
(String, List<String>) _splitOptions(String line) {
  final opens = line.startsWith('-');
  final at = opens ? 0 : line.indexOf(' -') + 1;
  if (at == 0 && !opens) return (line, const []);
  return (
    trimBlank(line.substring(0, at)),
    [
      for (final option in line.substring(at).split(_blanks))
        if (option != '') option,
    ],
  );
}

bool _isHashOption(String option) =>
    option == '--hash' || option.startsWith('--hash=');

/// Whether pip finds a hash on the line, of any algorithm: one is enough for it to check every
/// requirement of the file.
bool carriesHash(String line) => _splitOptions(line).$2.any(_isHashOption);

/// Where the package or extra name at [at] ends, or -1.
int _nameEnd(String text, int at) {
  final name = _token(_name, text, at);
  return name == '' || '._-'.contains(name[name.length - 1])
      ? -1
      : at + name.length;
}

/// Where the bracketed extras whose `[` is at [at] end, or -1. `[]` is no extra.
int _extrasEnd(String text, int at) {
  at = _skipBlank(text, at + 1);
  if (_has(text, at, ']')) return at + 1;
  for (;;) {
    final end = _nameEnd(text, at);
    if (end == -1) return -1;
    at = _skipBlank(text, end);
    if (_has(text, at, ']')) return at + 1;
    if (!_has(text, at, ',')) return -1;
    at = _skipBlank(text, at + 1);
  }
}

/// The version clauses [text] is, none for no text, or null when it is something else.
List<(String, String)>? _clausesOf(String text) {
  final found = <(String, String)>[];
  if (text == '') return found;
  for (var at = 0; ; at += 1) {
    at = _skipBlank(text, at);
    final operator = _token(_operator, text, at);
    if (operator == '') return null;
    at = _skipBlank(text, at + operator.length);
    final version = _token(_version, text, at);
    if (version == '') return null;
    found.add((operator, version));
    at = _skipBlank(text, at + version.length);
    if (at == text.length) return found;
    if (text[at] != ',') return null;
  }
}

/// The version clauses [text] is, bare or in parentheses as PEP 508 allows, or null.
List<(String, String)>? _versionsOf(String text) {
  if (!text.startsWith('(')) return _clausesOf(text);
  if (!text.endsWith(')')) return null;
  return _clausesOf(trimBlank(text.substring(1, text.length - 1)));
}

/// The `algorithm:digest` of each `--hash` option, written with `=` or a space. Throws
/// [_Refusal] for any other option and for a hash that is not one.
List<String> _hashesOf(List<String> options) {
  const notDigest = _Refusal('a hash that is not an algorithm and a digest');
  final found = <String>[];
  for (var at = 0; at < options.length; at += 1) {
    final option = options[at];
    if (option == '--hash') {
      at += 1;
      if (at == options.length) throw notDigest;
      found.add(options[at]);
    } else if (option.startsWith('--hash=')) {
      found.add(option.substring('--hash='.length));
    } else {
      throw const _Refusal('an option other than --hash');
    }
  }
  if (!found.every(_hash.hasMatch)) throw notDigest;
  return found;
}

enum _Wanted { value, operator, otherValue, joint }

/// Whether [text] is an environment marker: comparisons joined by `and` and `or`, in parentheses
/// or not. The names of the variables are left to pip.
bool _isMarker(String text) {
  var depth = 0;
  var wanted = _Wanted.value;
  var at = _skipBlank(text, 0);
  while (at < text.length) {
    final word = _token(_word, text, at);
    var end = at + word.length;
    switch (wanted) {
      case _Wanted.value when text[at] == '(':
        depth += 1;
        end = at + 1;
      case _Wanted.value || _Wanted.otherValue:
        final quoted = _token(_text, text, at);
        if (quoted != '') {
          end = at + quoted.length;
        } else if (const ['', 'and', 'or', 'in', 'not'].contains(word)) {
          return false;
        }
        wanted = wanted == _Wanted.value ? _Wanted.operator : _Wanted.joint;
      case _Wanted.operator:
        final operator = _token(_operator, text, at);
        if (operator != '') {
          end = at + operator.length;
        } else if (word == 'not') {
          end = _skipBlank(text, end);
          if (_token(_word, text, end) != 'in') return false;
          end += 2;
        } else if (word != 'in') {
          return false;
        }
        wanted = _Wanted.otherValue;
      case _Wanted.joint:
        if (text[at] == ')' && depth > 0) {
          depth -= 1;
          end = at + 1;
        } else if (word == 'and' || word == 'or') {
          wanted = _Wanted.value;
        } else {
          return false;
        }
    }
    at = _skipBlank(text, end);
  }
  return wanted == _Wanted.joint && depth == 0;
}

/// One of [requirementLines] as `name[extras] clauses ; marker` and its hashes. Throws [_Refusal]
/// for a line that is anything else.
_Requirement _parseRequirement(String line) {
  const shape = _Refusal('not a name with its extras, versions and marker');
  final (text, options) = _splitOptions(line);
  if (text == '') {
    throw const _Refusal('an option, and only requirements are read');
  }
  final semicolon = text.indexOf(';');
  final wanted = trimBlank(
    semicolon == -1 ? text : text.substring(0, semicolon),
  );
  // A marker's quoted string may hold `@` or `://`; before the marker they make a URL.
  if (wanted.contains('://') || wanted.contains('@')) {
    throw const _Refusal('a direct URL');
  }
  final hashes = _hashesOf(options);
  if (_variable.hasMatch(line)) {
    throw const _Refusal('a variable, which pip would expand');
  }
  if (wanted.contains('/') || wanted.contains('\\') || wanted.startsWith('.')) {
    throw const _Refusal('a path');
  }
  final end = _nameEnd(wanted, 0);
  if (end == -1) throw shape;
  var after = _skipBlank(wanted, end);
  if (_has(wanted, after, '[')) {
    after = _extrasEnd(wanted, after);
    if (after == -1) throw shape;
    after = _skipBlank(wanted, after);
  }
  final clauses = _versionsOf(wanted.substring(after));
  if (clauses == null ||
      (semicolon != -1 && !_isMarker(text.substring(semicolon + 1)))) {
    throw shape;
  }
  final name = wanted.substring(0, end);
  final file = asciiLower(clauses.isEmpty ? name : wanted);
  if (_archives.any(file.endsWith)) {
    throw const _Refusal(
      'the name of an archive, which pip would install as a file',
    );
  }
  return (
    name: asciiLower(name.replaceAll(_separators, '-')),
    clauses: clauses,
    hashes: hashes,
  );
}

/// The normalized name and version of each requirement whose first clause pins it, with `==` or
/// `===`. A line that is no requirement is left out: [checkRequirements] refuses its file.
Map<String, String> pinnedVersions(String text) {
  final out = <String, String>{};
  for (final (_, line) in requirementLines(text)) {
    final _Requirement found;
    try {
      found = _parseRequirement(line);
    } on _Refusal {
      continue;
    }
    if (found.clauses.isEmpty) continue;
    final (operator, version) = found.clauses.first;
    if (operator == '==' || operator == '===') out[found.name] = version;
  }
  return out;
}

/// Refuses a requirements file before pip reads it, unless every line is a requirement
/// (`name[extras] versions ; marker`, with `--hash` options) or a comment.
///
/// pip would otherwise follow `-r` and `-c`, change the index, expand a variable or install a
/// URL, a path or an archive. In a [locked] file each requirement also has exactly one version
/// clause, an `==`, and at least one hash, and every hash is `sha256:` and 64 hexadecimal digits.
///
/// Throws `invalid-requirements` on the first line refused, with the reason as its subject and
/// the line's number; the line's text, which may hold a credential, is never quoted.
void checkRequirements(String text, bool locked) {
  AosError refused(String why, int number) =>
      AosError('invalid-requirements', why).onLine(number);
  for (final (number, line) in requirementLines(text)) {
    final _Requirement found;
    try {
      found = _parseRequirement(line);
    } on _Refusal catch (refusal) {
      throw refused(refusal.why, number);
    }
    if (locked &&
        (found.clauses.length != 1 || found.clauses.first.$1 != '==')) {
      throw refused('a requirement not pinned with ==', number);
    }
    if (locked && found.hashes.isEmpty) {
      throw refused('a requirement without a hash', number);
    }
    if (locked && !found.hashes.every(_lockHash.hasMatch)) {
      throw refused(
        'a hash that is not sha256: and 64 hexadecimal digits',
        number,
      );
    }
  }
}
