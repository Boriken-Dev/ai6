import 'dart:convert';

import 'package:caney/appearance.dart' show AppearanceChoice;
import 'package:guatiao/guatiao.dart' as guatiao;
import 'package:guatiao_serde/guatiao_serde.dart' as serde;

import '../routes/oo_route.dart';
import '../sso/single_sign_on.dart' show SignInByTicket;
import '../theme/oo_art.dart';
import 'oo_schema.dart';
import 'oo_settings.g.dart';
import 'settings_status.dart';

/// The formats a configuration document can be written in.
typedef ConfigFormat = serde.Format;

/// The extensions a configuration file may have.
const configExtensions = ['cfg', 'toml', 'json', 'yaml', 'yml'];

/// Reads a configuration document through `guatiao_serde`, the one reader the Rust programs read
/// through too (`ai6::bootstrap::format`): `ai6.cfg`, and a record shown to a person.
///
/// A file's extension names its format (`.toml`, `.json`, `.yaml`, `.yml`); a `.cfg` file, or text
/// with no name, names it on its first line, `#!json`, `#!yaml` (`#!yml`) or `#!toml` (the last
/// word of the line, after any `/` or `\`, read without case or leading dots); a document starting
/// `%YAML` is YAML; anything else is TOML. Nothing is guessed from the content. One byte order
/// mark is dropped. What each format makes of a scalar is `guatiao_serde`'s, not this file's:
/// `test/fixtures/config_format_vectors.json` holds what the Rust reader makes of a list of
/// documents, and a test here reads the same documents and must agree.
///
/// Throws a [FormatException] saying where a parser stopped, and never what the document held:
/// the file may hold another program's secret.
Map<String, Object?> readConfig(
  String text, {
  String? path,
  String label = 'ai6.cfg',
}) {
  final value = _readConfigValue(text, path: path, label: label);
  try {
    return (value.toDart() as Map).cast<String, Object?>();
  } finally {
    value.close();
  }
}

guatiao.Value _readConfigValue(
  String text, {
  String? path,
  String label = 'ai6.cfg',
}) {
  final format = declaredConfigFormat(text, path: path, label: label);
  final body = configBody(text, path);
  final guatiao.Value decoded;
  try {
    decoded = serde.loads(body, format: format);
  } on serde.ParseError catch (error) {
    final line = error.line == 0
        ? ''
        : ' at line ${error.line + _removedLines(text, body)}'
              '${error.column == 0 ? '' : ', column ${error.column}'}';
    throw FormatException(
      '$label is not valid ${format.name}$line: ${error.message}',
    );
  } on FormatException {
    throw FormatException('$label is not valid ${format.name}');
  }
  if (decoded.isNull) {
    decoded.close();
    return guatiao.Value.fromDart(const {});
  }
  if (decoded.tag != guatiao.Tag.map) {
    decoded.close();
    throw FormatException('$label is not a table');
  }
  return decoded;
}

/// [document] as text in [format], for a person to read and edit; it reads back to the same
/// document through [readConfig].
///
/// Throws a [FormatException] when the document has no form in [format], such as a null in a list
/// in TOML.
String writeConfig(Map<String, Object?> document, ConfigFormat format) {
  try {
    final text = serde.render(document, format: format, pretty: true);
    return text.endsWith('\n') ? text : '$text\n';
  } on Object {
    throw FormatException(
      'a null or a value ${format.name.toUpperCase()} cannot hold',
    );
  }
}

/// The format a file named [path] fixes by its extension; `null` when its first line may say, or
/// when there is no name.
///
/// Throws a [FormatException] for an extension no format takes, as the Rust programs do.
ConfigFormat? fixedConfigFormat(String? path, {String label = 'ai6.cfg'}) {
  if (path == null) return null;
  final name = path.split(RegExp(r'[/\\]')).last;
  final dot = name.lastIndexOf('.');
  final extension = dot < 1 ? '' : name.substring(dot + 1).toLowerCase();
  return switch (extension) {
    'cfg' => null,
    'toml' => ConfigFormat.toml,
    'json' => ConfigFormat.json,
    'yaml' || 'yml' => ConfigFormat.yaml,
    _ => throw FormatException(
      '$label: the extension must be one of ${configExtensions.join(', ')}',
    ),
  };
}

/// The format of [text], a file named [path] or one with no name.
///
/// Throws a [FormatException] for a name no format answers to, listing json, toml and yaml.
ConfigFormat declaredConfigFormat(
  String text, {
  String? path,
  String label = 'ai6.cfg',
}) {
  final fixed = fixedConfigFormat(path, label: label);
  if (fixed != null) return fixed;
  final plain = withoutBom(text);
  final firstLine = plain.split('\n').first.trimRight();
  if (firstLine.startsWith('#!')) {
    final words = firstLine.substring(2).trim().split(RegExp(r'\s+'));
    var name = words.isEmpty ? '' : words.last;
    name = name
        .split(RegExp(r'[/\\]'))
        .last
        .toLowerCase()
        .replaceFirst(RegExp(r'^\.+'), '');
    return switch (name) {
      'json' => ConfigFormat.json,
      'yaml' || 'yml' => ConfigFormat.yaml,
      'toml' => ConfigFormat.toml,
      _ => throw FormatException(
        '$label: the first line names no format; one of json, toml, yaml',
      ),
    };
  }
  if (plain.startsWith('%YAML')) return ConfigFormat.yaml;
  return ConfigFormat.toml;
}

/// [text] without its byte order mark.
String withoutBom(String text) =>
    text.startsWith('\u{feff}') ? text.substring(1) : text;

/// The text without its `#!` line, which no parser sees; a fixed extension does not read one.
String configBody(String text, String? path) {
  final plain = withoutBom(text);
  if (fixedConfigFormat(path) != null || !plain.startsWith('#!')) return plain;
  final end = plain.indexOf('\n');
  return end < 0 ? '' : plain.substring(end + 1);
}

/// What [writeConfig]'s text follows when a document is written back: the `#!` line, with its
/// newline, when the name does not fix the format and the first line names one; a `%YAML` directive
/// and the `---` after it; else nothing.
String configHeader(String text, {String? path}) {
  final plain = withoutBom(text);
  final firstLine = plain.split('\n').first;
  final fixed = fixedConfigFormat(path);
  if (plain.startsWith('%YAML') &&
      (fixed == null || fixed == ConfigFormat.yaml)) {
    return '$firstLine\n---\n';
  }
  return fixed == null && firstLine.startsWith('#!') ? '$firstLine\n' : '';
}

/// How many lines [configBody] took off the top of [text]: one for a `#!` line, else none.
int _removedLines(String text, String body) =>
    withoutBom(text).length == body.length ? 0 : 1;

/// What Outer Office reads of `ai6.cfg`, the one bootstrap file of a host or a user: where
/// Universal Exports is, and `[oo]`: the deployment's look, Moneypenny's chat sizes and
/// the bounds of routes. The person's gateway record supplies their choices over the defaults.
/// The file's other sections belong to other programs.
///
/// The file is read by [readConfig], which names its format by extension or first line. Unknown
/// sections, and unknown tables and keys of `[oo]`, are refused, by name and never quoting a
/// value; `[oo.assets]` belongs to the web page's bootstrap and is left alone.
class OoConfig {
  const OoConfig({
    this.unexUrl,
    this.caFile,
    this.negotiate = SignInByTicket.auto,
    this.spn,
    this.choice = const AppearanceChoice(),
    this.backdrop = OoDefaults.appearanceBackdrop,
    this.tableDensity = OoDefaults.appearanceTableDensity,
    this.missionsAsTable = OoDefaults.appearanceMissionsAsTable,
    this.runsAsTable = OoDefaults.appearanceRunsAsTable,
    this.chat = const ChatSettings(),
    this.routeTextBytes,
    this.limits = const OoLimits(),
    this.notices = const NoticeChoices(),
    this.art = const OoArtLimits(),
    this.settings = const {},
  });

  /// `[unex] url`: Universal Exports' origin.
  final Uri? unexUrl;

  /// `[unex] ca_file`: a PEM file of more certificate authorities to trust for Universal
  /// Exports, relative to the file that names it. The web has its browser's.
  final String? caFile;

  /// `[unex] negotiate`: when the app signs in by itself with the computer's Kerberos ticket.
  final SignInByTicket negotiate;

  /// `[unex] spn`: the Kerberos service a ticket is asked for on Windows, `HTTP/NAME`; by
  /// default `HTTP/` and the host of [unexUrl]. A browser chooses its own.
  final String? spn;

  /// `[oo.appearance] look` and `mode`, each empty where the file does not set it.
  final AppearanceChoice choice;

  final bool backdrop;
  final String tableDensity;
  final bool missionsAsTable;
  final bool runsAsTable;

  /// `[oo.chat]`: Moneypenny's chat sizes and timing.
  final ChatSettings chat;

  /// `[oo.routes] text_bytes`: the longest `text` filter a route may carry, in bytes; `null`
  /// keeps [OoRouteLimits.defaultTextBytes].
  final int? routeTextBytes;

  /// `[oo.art]`: how large a hero picture may be fetched.
  final OoArtLimits art;

  /// `[oo.refresh]`, `.controls`, `.pages`, `.terminal` and `.limits`: how often pages ask
  /// again, how a control is followed, how much a page asks for, the terminal's pace and how
  /// much a field takes.
  final OoLimits limits;

  /// `[oo.notices]`: what the person wants to be told while no window of the app is looked at.
  final NoticeChoices notices;

  /// The explicitly configured `[oo]` tables, for the settings form.
  final Map<String, Object?> settings;

  /// The route limits this file sets, over the defaults.
  OoRouteLimits get routeLimits => routeTextBytes == null
      ? const OoRouteLimits()
      : OoRouteLimits(textBytes: routeTextBytes!);

  /// The defaults: no origin, no look, the default chat and the default route limits.
  static const none = OoConfig();

  /// Reads an `ai6.cfg`'s text. [path] is the file's, when it has one: its extension may fix the
  /// format.
  ///
  /// Throws a [FormatException] naming the format, the table or the key that is wrong, and never
  /// a value: the file may hold another program's secret. A `theme` is not in force, and [warn] is
  /// told what to write in its place.
  factory OoConfig.parse(
    String text, {
    String? path,
    void Function(String message)? warn,
  }) =>
      OoConfig.fromDocument(_withoutTheme(readConfig(text, path: path), warn));

  /// [document] without `[oo.appearance] theme`, which `look` and `mode` took the place of.
  static Map<String, Object?> _withoutTheme(
    Map<String, Object?> document,
    void Function(String message)? warn,
  ) {
    if (document case {'oo': {'appearance': {'theme': final theme}}}) {
      final moved = choiceOfTheme(theme);
      warn?.call(
        'ai6.cfg: [oo.appearance] theme is look and mode now: '
        '${moved == null ? '' : 'in place of theme = "$theme" '}'
        'write look = "${moved?.look ?? 'office'}" and '
        'mode = "${moved?.mode ?? 'system'}"',
      );
      final oo = document['oo']! as Map;
      return {
        ...document,
        'oo': {
          ...oo.cast<String, Object?>(),
          'appearance': {...(oo['appearance'] as Map).cast<String, Object?>()}
            ..remove('theme'),
        },
      };
    }
    return document;
  }

  /// The look and mode that draw what [theme], the one setting before them, drew; null for none it
  /// had.
  static AppearanceChoice? choiceOfTheme(Object? theme) => _themes[theme];

  static const _themes = {
    'night-ops': AppearanceChoice(look: 'office', mode: 'dark'),
    'light': AppearanceChoice(look: 'office', mode: 'light'),
    'classic': AppearanceChoice(look: 'dossier', mode: 'light'),
    'dusk': AppearanceChoice(look: 'dossier', mode: 'dark'),
    'black-ops': AppearanceChoice(look: 'black-ops', mode: 'dark'),
    'red-file': AppearanceChoice(look: 'red-file', mode: 'dark'),
    'system': AppearanceChoice(look: 'office', mode: 'system'),
  };

  /// Reads the public file a gateway serves, which another version may have written: what this app
  /// cannot read of `[oo]` costs that key, and [warn] is told its name, never its value.
  factory OoConfig.parsePublic(
    String text, {
    void Function(String message)? warn,
  }) {
    final document = _withoutTheme(readConfig(text), warn);
    final oo = document['oo'];
    if (oo is! Map) return OoConfig.fromDocument(document);
    final sorted = sortSettings(oo.cast<String, Object?>());
    for (final MapEntry(key: table, value: held) in sorted.unread.entries) {
      final keys = OoSchema.tables.contains(table) && held is Map
          ? [for (final key in held.keys) 'oo.$table.$key']
          : ['oo.$table'];
      for (final key in keys) {
        warn?.call('ai6.cfg: this version cannot read $key; using its default');
      }
    }
    return OoConfig.fromDocument({...document, 'oo': sorted.read});
  }

  /// `[oo]` settings another version may have written, in what this app reads and what it cannot:
  /// a table or a key it does not know, or a value it does not take.
  static ({Map<String, Object?> read, Map<String, Object?> unread})
  sortSettings(Map<String, Object?> settings) {
    final read = <String, Object?>{};
    final unread = <String, Object?>{};
    void put(Map<String, Object?> into, String table, String key, Object? it) =>
        into[table] = {
          ...?(into[table] as Map?)?.cast<String, Object?>(),
          key: it,
        };
    bool reads(Map<String, Object?> oo) {
      try {
        OoConfig.fromDocument({'oo': oo});
        return true;
      } on FormatException {
        return false;
      }
    }

    for (final MapEntry(key: table, value: held) in settings.entries) {
      if (reads({table: held})) {
        read[table] = held;
      } else if (held is! Map || !OoSchema.tables.contains(table)) {
        unread[table] = held;
      } else {
        for (final MapEntry(:key, :value)
            in held.cast<String, Object?>().entries) {
          // The chat's widths are held against each other below.
          final fits = _chatWidths.contains(key) && table == 'chat'
              ? value == null || OoSchema.refusal(table, key, value) == null
              : reads({
                  table: {key: value},
                });
          put(fits ? read : unread, table, key, value);
        }
      }
    }
    for (final unfit in [_chatWidths.take(1), _chatWidths.skip(1)]) {
      if (reads(read)) break;
      final chat = {...?(read['chat'] as Map?)?.cast<String, Object?>()};
      for (final key in unfit) {
        if (chat.containsKey(key)) put(unread, 'chat', key, chat.remove(key));
      }
      read['chat'] = chat;
      if (chat.isEmpty) read.remove('chat');
    }
    return (read: read, unread: unread);
  }

  static const _chatWidths = ['width', 'min_width', 'max_width'];

  /// Reads the same settings from a decoded file or the signed-in person's record.
  factory OoConfig.fromDocument(Map<String, Object?> document) {
    final value = guatiao.Value.fromDart(document);
    try {
      return OoConfig._fromValue(value);
    } finally {
      value.close();
    }
  }

  factory OoConfig._fromValue(guatiao.Ref document) {
    final root = document.asMap();
    const sections = {'provider', 'registry', 'unex', 'station', 'oo'};
    for (final key in root.keys) {
      if (!sections.contains(key)) {
        throw FormatException('ai6.cfg: unknown section [$key]');
      }
    }
    guatiao.MapRef? section(String name) {
      final value = root[name];
      if (value == null || value.isNull) return null;
      if (value.tag != guatiao.Tag.map) {
        throw FormatException('ai6.cfg: [$name] is not a table');
      }
      return value.asMap();
    }

    final oo = section('oo');
    final written = oo == null
        ? const <String, Object?>{}
        : (oo.toDart() as Map).cast<String, Object?>();
    OoSchema.validate(written);
    final settings = oo == null ? const OoSettings() : OoSettings.fromValue(oo);
    final held = settings.chat ?? const OoSettingsChat();
    const defaults = ChatSettings();
    final chat = ChatSettings(
      layout: held.layout ?? defaults.layout,
      followAtOnce: held.followAtOnce ?? defaults.followAtOnce,
      lastConversation: held.lastConversation,
      read: held.read,
      minWidth: held.minWidth ?? defaults.minWidth,
      maxWidth: held.maxWidth ?? defaults.maxWidth,
      side: held.side ?? defaults.side,
      width: held.width ?? defaults.width,
      widthStep: held.widthStep ?? defaults.widthStep,
      minPageWidth: held.minPageWidth ?? defaults.minPageWidth,
      textWidth: held.textWidth ?? defaults.textWidth,
      windowWidth: held.windowWidth ?? defaults.windowWidth,
      windowHeight: held.windowHeight ?? defaults.windowHeight,
      floatLeft: held.floatLeft,
      floatTop: held.floatTop,
      floatWidth: held.floatWidth ?? defaults.floatWidth,
      floatHeight: held.floatHeight ?? defaults.floatHeight,
      minHeight: held.minHeight ?? defaults.minHeight,
      transitionMs: held.transitionMs ?? defaults.transitionMs,
      connectTimeout: _duration(held.connectTimeout, defaults.connectTimeout),
      retryDelay: _duration(held.retryDelay, defaults.retryDelay),
      retryMaxDelay: _duration(held.retryMaxDelay, defaults.retryMaxDelay),
    );
    if (chat.minWidth > chat.maxWidth ||
        chat.width < chat.minWidth ||
        chat.width > chat.maxWidth) {
      throw const FormatException(
        'ai6.cfg: oo.chat.width is not between chat.min_width and chat.max_width',
      );
    }
    final unex = section('unex');
    String? text(String key) {
      final value = unex?[key];
      if (value == null || value.isNull) return null;
      if (value.tag != guatiao.Tag.string) {
        throw FormatException('ai6.cfg: unex.$key is not text');
      }
      return value.stringOr('');
    }

    final url = text('url');
    final origin = url == null ? null : Uri.tryParse(url);
    if (url != null &&
        (origin == null || !origin.hasScheme || origin.host.isEmpty)) {
      throw const FormatException('ai6.cfg: unex.url is not an origin');
    }
    final when = text('negotiate');
    final negotiate = when == null
        ? SignInByTicket.auto
        : SignInByTicket.of(when);
    if (negotiate == null) {
      throw const FormatException(
        'ai6.cfg: unex.negotiate is not auto, after_success or off',
      );
    }
    return OoConfig(
      unexUrl: origin,
      caFile: text('ca_file'),
      negotiate: negotiate,
      spn: text('spn'),
      choice: AppearanceChoice(
        look: settings.appearance?.look ?? '',
        mode: settings.appearance?.mode ?? '',
      ),
      backdrop: settings.appearance?.backdrop ?? OoDefaults.appearanceBackdrop,
      tableDensity:
          settings.appearance?.tableDensity ??
          OoDefaults.appearanceTableDensity,
      missionsAsTable:
          settings.appearance?.missionsAsTable ??
          OoDefaults.appearanceMissionsAsTable,
      runsAsTable:
          settings.appearance?.runsAsTable ?? OoDefaults.appearanceRunsAsTable,
      chat: chat,
      routeTextBytes: settings.routes?.textBytes,
      limits: OoLimits._fromSettings(settings),
      notices: NoticeChoices(
        approvals: settings.notices?.approvals ?? OoDefaults.noticesApprovals,
        answers: settings.notices?.answers ?? OoDefaults.noticesAnswers,
      ),
      settings: Map.unmodifiable(written),
      art: OoArtLimits(
        maxWidth: settings.art?.maxWidth ?? OoDefaults.artMaxWidth,
      ),
    );
  }
}

/// How long an `ai6.cfg` value of seconds is, whole or fractional, in a [Duration].
Duration _seconds(double seconds) =>
    Duration(microseconds: (seconds * Duration.microsecondsPerSecond).round());

Duration _duration(double? value, Duration fallback) =>
    value == null ? fallback : _seconds(value);

/// How often each page asks again, `ai6.cfg`'s `[oo.refresh]` table, in seconds; `0` turns a
/// page's automatic refresh off.
class RefreshSettings {
  const RefreshSettings({
    this.runs = defaultRuns,
    this.overview = defaultOverview,
    this.timeline = defaultTimeline,
    this.pools = defaultPools,
    this.slow = defaultSlow,
    this.profile = defaultProfile,
    this.hidden = defaultHidden,
    this.silentIntervals = defaultSilentIntervals,
    this.renewBefore = defaultRenewBefore,
    this.renewRetry = defaultRenewRetry,
  });

  static const defaultRuns = OoDefaults.refreshRuns;
  static const defaultOverview = OoDefaults.refreshOverview;
  static const defaultTimeline = OoDefaults.refreshTimeline;
  static const defaultPools = OoDefaults.refreshPools;
  static const defaultSlow = OoDefaults.refreshSlow;
  static const defaultProfile = OoDefaults.refreshProfile;
  static const defaultHidden = OoDefaults.refreshHidden;
  static const defaultSilentIntervals = OoDefaults.refreshSilentIntervals;
  static const defaultRenewBefore = OoDefaults.refreshRenewBefore;
  static const defaultRenewRetry = OoDefaults.refreshRenewRetry;

  /// `runs`: what the page shown displays from the board of Runs, Stations and
  /// Missions.
  final Duration? runs;

  /// `overview`: the overview's activity.
  final Duration? overview;

  /// `timeline`: the Operation timeline.
  final Duration? timeline;

  /// `pools`: the account pools.
  final Duration? pools;

  /// `slow`: what the page shown does not display but the bell and the search need: Runs,
  /// Stations, held briefs, green ink requests and Mission proposals; `null` (0) reads them
  /// with every refresh.
  final Duration? slow;

  /// `profile`: who the person is and what they may do, which changes rarely; `null` (0) reads
  /// it only at sign-in and when the operator menu opens.
  final Duration? profile;

  /// `hidden`: everything, while the tab or window cannot be seen; `null` (0) reads nothing
  /// until it can.
  final Duration? hidden;

  /// `silent_intervals`: a Station that has not checked in for this many refresh intervals
  /// (of `runs`) is shown as silent.
  final int silentIntervals;

  /// `renew_before`: how long before the access token ends the app renews it, and before the
  /// sign-in itself ends the person is told; `null` (0) does neither, and the sign-in ends with
  /// the token. A shorter lifetime than this is renewed halfway through.
  final Duration? renewBefore;

  /// `renew_retry`: how soon a renewal that failed is tried again when [runs] is off; else
  /// it is tried again at [runs].
  final Duration renewRetry;
}

/// How a control is followed, `ai6.cfg`'s `[oo.controls]` table, in seconds.
class ControlSettings {
  const ControlSettings({
    this.wait = defaultWait,
    this.poll = defaultPoll,
    this.confirming = defaultConfirming,
  });

  static const defaultWait = OoDefaults.controlsWait;
  static const defaultPoll = OoDefaults.controlsPoll;
  static const defaultConfirming = OoDefaults.controlsConfirming;

  /// `wait`: how long to follow a control for the Station's outcome; `0` returns once it is
  /// queued.
  final Duration wait;

  /// `poll`: how often to ask for its status meanwhile.
  final Duration poll;

  /// `confirming`: how long a proposal of Moneypenny's may stay "applying" before its card
  /// says the outcome is unknown.
  final Duration confirming;
}

/// How much a page asks for, `ai6.cfg`'s `[oo.pages]` table.
class PageSettings {
  const PageSettings({
    this.timeline = OoDefaults.pagesTimeline,
    this.audit = OoDefaults.pagesAudit,
    this.summary = OoDefaults.pagesSummary,
    this.search = OoDefaults.pagesSearch,
  });

  /// `timeline`: items in one page of an Operation's timeline.
  final int timeline;

  /// `audit`: records in the audit log.
  final int audit;

  /// `summary`: items of recent activity, Operations and Stations a summary lists.
  final int summary;

  /// `search`: results the top bar's search lists at once.
  final int search;
}

/// The live terminal's pace, `ai6.cfg`'s `[oo.terminal]` table.
class TerminalSettings {
  const TerminalSettings({
    this.scrollbackLines = OoDefaults.terminalScrollbackLines,
    this.waitingOutputBytes = OoDefaults.terminalWaitingOutputBytes,
    this.fontSize = OoDefaults.terminalFontSize,
    this.connectTimeout = OoDefaults.terminalConnectTimeout,
    this.retryDelay = OoDefaults.terminalRetryDelay,
    this.retryMaxDelay = OoDefaults.terminalRetryMaxDelay,
  });

  /// `scrollback_lines`: lines the terminal keeps.
  final int scrollbackLines;

  /// `waiting_output_bytes`: output kept while the terminal has not drawn it.
  final int waitingOutputBytes;

  /// `font_size`: the size of the terminal's text.
  final int fontSize;

  /// `connect_timeout`: how long the socket may take to open.
  final Duration connectTimeout;

  /// `retry_delay`: the wait before the first reconnect; each next one doubles, up to
  /// [retryMaxDelay].
  final Duration retryDelay;

  /// `retry_max_delay`: the longest wait between reconnects.
  final Duration retryMaxDelay;
}

/// How much a text field takes, `ai6.cfg`'s `[oo.limits]` table, in characters (a green ink note
/// in bytes); `0` takes the bound away.
class InputSettings {
  const InputSettings({
    this.missionTitleChars = OoDefaults.limitsMissionTitleChars,
    this.missionPromptChars = OoDefaults.limitsMissionPromptChars,
    this.reasonChars = OoDefaults.limitsReasonChars,
    this.noteBytes = OoDefaults.limitsNoteBytes,
  });

  /// `mission_title_chars`: a new Mission's title.
  final int missionTitleChars;

  /// `mission_prompt_chars`: a new Mission's instructions.
  final int missionPromptChars;

  /// `reason_chars`: the reason for lowering an Agent's clearance.
  final int reasonChars;

  /// `note_bytes`: a green ink note, in bytes, as the gateway and the Registry count it.
  final int noteBytes;

  /// A text field's `maxLength` for a bound: none when it is `0`.
  static int? field(int chars) => chars == 0 ? null : chars;
}

/// Everything in `ai6.cfg`'s `[oo]` that tunes how Outer Office asks and what it accepts; every value
/// defaults to the one here.
class OoLimits {
  const OoLimits({
    this.refresh = const RefreshSettings(),
    this.controls = const ControlSettings(),
    this.pages = const PageSettings(),
    this.terminal = const TerminalSettings(),
    this.inputs = const InputSettings(),
    this.agents = const AgentSettings(),
    this.secretPromptRoots = const [],
  });

  final RefreshSettings refresh;
  final ControlSettings controls;
  final PageSettings pages;
  final TerminalSettings terminal;
  final InputSettings inputs;

  /// `[oo.agents]`: the origins a web page may reach agents at and whether an agent that cannot
  /// prove who it is may connect.
  final AgentSettings agents;

  /// `[oo.secret_prompts] roots`: Ed25519 keys (`ed25519:` and 64 hex digits) a deployment trusts to
  /// certify secret-prompt identities; they are in this device's trust store from the start.
  final List<String> secretPromptRoots;

  /// Converts the generated value to the types used by the app's timers and controls.
  factory OoLimits._fromSettings(OoSettings settings) {
    final refresh = settings.refresh ?? const OoSettingsRefresh();
    final controls = settings.controls ?? const OoSettingsControls();
    final pages = settings.pages ?? const OoSettingsPages();
    final terminal = settings.terminal ?? const OoSettingsTerminal();
    final inputs = settings.limits ?? const OoSettingsLimits();
    const refreshDefaults = RefreshSettings();
    const controlDefaults = ControlSettings();
    const pageDefaults = PageSettings();
    const terminalDefaults = TerminalSettings();
    const inputDefaults = InputSettings();
    Duration? interval(double? value, Duration? base) => value == null
        ? base
        : value == 0
        ? null
        : _seconds(value);

    return OoLimits(
      refresh: RefreshSettings(
        runs: interval(refresh.runs, refreshDefaults.runs),
        overview: interval(refresh.overview, refreshDefaults.overview),
        timeline: interval(refresh.timeline, refreshDefaults.timeline),
        pools: interval(refresh.pools, refreshDefaults.pools),
        slow: interval(refresh.slow, refreshDefaults.slow),
        profile: interval(refresh.profile, refreshDefaults.profile),
        hidden: interval(refresh.hidden, refreshDefaults.hidden),
        silentIntervals:
            refresh.silentIntervals ?? refreshDefaults.silentIntervals,
        renewBefore: interval(refresh.renewBefore, refreshDefaults.renewBefore),
        renewRetry: _duration(refresh.renewRetry, refreshDefaults.renewRetry),
      ),
      controls: ControlSettings(
        wait: _duration(controls.wait, controlDefaults.wait),
        poll: _duration(controls.poll, controlDefaults.poll),
        confirming: _duration(controls.confirming, controlDefaults.confirming),
      ),
      pages: PageSettings(
        timeline: pages.timeline ?? pageDefaults.timeline,
        audit: pages.audit ?? pageDefaults.audit,
        summary: pages.summary ?? pageDefaults.summary,
        search: pages.search ?? pageDefaults.search,
      ),
      terminal: TerminalSettings(
        scrollbackLines:
            terminal.scrollbackLines ?? terminalDefaults.scrollbackLines,
        waitingOutputBytes:
            terminal.waitingOutputBytes ?? terminalDefaults.waitingOutputBytes,
        fontSize: terminal.fontSize ?? terminalDefaults.fontSize,
        connectTimeout: _duration(
          terminal.connectTimeout,
          terminalDefaults.connectTimeout,
        ),
        retryDelay: _duration(terminal.retryDelay, terminalDefaults.retryDelay),
        retryMaxDelay: _duration(
          terminal.retryMaxDelay,
          terminalDefaults.retryMaxDelay,
        ),
      ),
      inputs: InputSettings(
        missionTitleChars:
            inputs.missionTitleChars ?? inputDefaults.missionTitleChars,
        missionPromptChars:
            inputs.missionPromptChars ?? inputDefaults.missionPromptChars,
        reasonChars: inputs.reasonChars ?? inputDefaults.reasonChars,
        noteBytes: inputs.noteBytes ?? inputDefaults.noteBytes,
      ),
      agents: AgentSettings._fromSettings(
        settings.agents ?? const OoSettingsAgents(),
      ),
      secretPromptRoots: _promptRoots(
        settings.secretPrompts?.roots ?? const [],
      ),
    );
  }
  static final _ed25519Key = RegExp(r'^ed25519:[0-9a-f]{64}$');

  static List<String> _promptRoots(List<String> listed) {
    if (!listed.every(_ed25519Key.hasMatch)) {
      throw const FormatException(
        'ai6.cfg: oo.secret_prompts.roots must list Ed25519 public keys',
      );
    }
    return List.unmodifiable(listed);
  }
}

/// Moneypenny's chat sizes and timing, `ai6.cfg`'s `[oo.chat]` table; every value defaults to
/// the one here. Widths are logical pixels.
class ChatSettings {
  const ChatSettings({
    this.layout = OoDefaults.chatLayout,
    this.followAtOnce = OoDefaults.chatFollowAtOnce,
    this.lastConversation,
    this.read = const [],
    this.minWidth = OoDefaults.chatMinWidth,
    this.maxWidth = OoDefaults.chatMaxWidth,
    this.side = OoDefaults.chatSide,
    this.width = OoDefaults.chatWidth,
    this.widthStep = OoDefaults.chatWidthStep,
    this.minPageWidth = OoDefaults.chatMinPageWidth,
    this.textWidth = OoDefaults.chatTextWidth,
    this.windowWidth = OoDefaults.chatWindowWidth,
    this.windowHeight = OoDefaults.chatWindowHeight,
    this.floatLeft,
    this.floatTop,
    this.floatWidth = OoDefaults.chatFloatWidth,
    this.floatHeight = OoDefaults.chatFloatHeight,
    this.minHeight = OoDefaults.chatMinHeight,
    this.transitionMs = OoDefaults.chatTransitionMs,
    this.connectTimeout = defaultConnectTimeout,
    this.retryDelay = defaultRetryDelay,
    this.retryMaxDelay = defaultRetryMaxDelay,
  });

  static const defaultConnectTimeout = OoDefaults.chatConnectTimeout;
  static const defaultRetryDelay = OoDefaults.chatRetryDelay;
  static const defaultRetryMaxDelay = OoDefaults.chatRetryMaxDelay;

  final String layout;
  final bool followAtOnce;
  final String? lastConversation;

  /// `read`: how far the person has read what each charge said, each `SCOPE TIME`.
  final List<String> read;

  /// `retry_delay`: the wait before her socket's first reconnect; each next one doubles, up to
  /// [retryMaxDelay].
  final Duration retryDelay;

  /// `retry_max_delay`: the longest wait between reconnects.
  final Duration retryMaxDelay;

  /// `min_width`, `max_width`: how narrow and wide the docked chat may be dragged.
  final double minWidth;
  final double maxWidth;

  /// `side`: `left` or `right`, which side of the window the docked chat sits on.
  final String side;

  /// `float_left`, `float_top`: where the floating chat's corner is, until the person moves it;
  /// null puts it at the lower right.
  final double? floatLeft;
  final double? floatTop;

  /// `float_width`, `float_height`: the floating chat's size until the person resizes it, and
  /// `min_height` the shortest it may be made.
  final double floatWidth;
  final double floatHeight;
  final double minHeight;

  /// `width`: the docked chat's width until the person drags it.
  final double width;

  /// `width_step`: how far an arrow key moves the drag handle.
  final double widthStep;

  /// `min_page_width`: the page keeps at least this much beside the docked chat.
  final double minPageWidth;

  /// `text_width`: the widest column her text keeps to when expanded.
  final double textWidth;

  /// `window_width`, `window_height`: the size her own window opens at (desktop).
  final double windowWidth;
  final double windowHeight;

  /// `transition_ms`: how long the chat takes to move; none when the system asks for no
  /// animations.
  final int transitionMs;

  /// `connect_timeout`: how long, in seconds, her socket may take to say it is ready before
  /// the chat says it failed and offers to try again.
  final Duration connectTimeout;

  /// [width] kept between [minWidth] and [maxWidth].
  double clamp(double width) => width.clamp(minWidth, maxWidth);
}

/// `text` with `[unex] url` set to [url], in the format it declares, keeping its `#!` line and
/// every other program's section. TOML and YAML are edited in place, so their comments stay; JSON
/// is written anew and has none.
///
/// Throws a [FormatException], rather than risk another program's settings, when the edit would
/// change anything else; such a file is edited by hand.
String withUnexUrl(String text, Uri url, {String? path}) {
  final format = declaredConfigFormat(text, path: path);
  final origin = url.toString();
  final header = configHeader(text, path: path);
  final body = configBody(text, path);
  final before = readConfig(text, path: path);
  final String written;
  switch (format) {
    case ConfigFormat.toml:
      written = '$header${_tomlWithUnexUrl(body, origin)}';
    case ConfigFormat.json || ConfigFormat.yaml:
      final document = Map<String, Object?>.of(before);
      document['unex'] = {
        ...?(document['unex'] as Map?)?.cast<String, Object?>(),
        'url': origin,
      };
      written = '$header${writeConfig(document, format)}';
  }
  Object? without(Map<String, Object?> document) {
    final unex = {...?(document['unex'] as Map?)?.cast<String, Object?>()};
    unex.remove('url');
    return jsonEncode({...document, 'unex': unex});
  }

  final after = readConfig(written, path: path);
  if (without(before) != without(after) ||
      (after['unex'] as Map?)?['url'] != origin) {
    throw const FormatException(
      'ai6.cfg: the address cannot be written here; edit the file by hand',
    );
  }
  return written;
}

/// The TOML [body] with `url` of its `[unex]` table replaced or added, every other line untouched.
String _tomlWithUnexUrl(String body, String origin) {
  final line = serde.render({
    'url': origin,
  }, format: ConfigFormat.toml).trimRight();
  final lines = body.split('\n');
  final newline = body.contains('\r\n') ? '\r' : '';
  final header = RegExp(r'^\s*\[\s*unex\s*\]\s*(#.*)?\r?$');
  final at = lines.indexWhere(header.hasMatch);
  if (at < 0) {
    final kept = body.isEmpty || body.endsWith('\n') ? body : '$body\n';
    return '$kept${kept.isEmpty ? '' : '\n'}[unex]\n$line\n';
  }
  for (var index = at + 1; index < lines.length; index++) {
    if (RegExp(r'^\s*\[').hasMatch(lines[index])) break;
    if (RegExp(r'^\s*url\s*=').hasMatch(lines[index])) {
      lines[index] = '$line$newline';
      return lines.join('\n');
    }
  }
  lines.insert(at + 1, '$line$newline');
  return lines.join('\n');
}

/// Where a web page may dial an agent a person added by hand, and whether an agent that cannot
/// prove who it is may connect: `ai6.cfg`'s `[oo.agents]` table. A web page's `connect-src` is
/// its own origin, so the deployment names the others here and in its proxy's policy; the
/// desktop app reads no origin.
class AgentSettings {
  const AgentSettings({
    this.origins = const [],
    this.unverified = OoDefaults.agentsUnverified,
    this.ai6ctlFromPath = OoDefaults.agentsAi6ctlFromPath,
  });

  /// `origins`: each `wss://host[:port]` or `ws://host[:port]` an agent may be dialed at; a bare
  /// `wss:` or `ws:` allows every host. Default: none.
  final List<String> origins;

  /// `unverified`: connect an agent whose identity is not verified. Default: off.
  final bool unverified;

  /// `ai6ctl_from_path`: the desktop app may look for `ai6ctl` on `PATH` when `AI6CTL` names none
  /// and it is not beside the app. Default: off.
  final bool ai6ctlFromPath;

  /// Checks the origins in the generated settings value before they can be dialed.
  factory AgentSettings._fromSettings(OoSettingsAgents settings) {
    for (final (at, origin) in settings.origins.indexed) {
      if (!_agentOrigin.hasMatch(origin)) {
        throw FormatException(
          'ai6.cfg: oo.agents.origins[$at] is not a ws: or wss: origin',
        );
      }
    }
    return AgentSettings(
      origins: List.unmodifiable(settings.origins),
      unverified: settings.unverified ?? OoDefaults.agentsUnverified,
      ai6ctlFromPath:
          settings.ai6ctlFromPath ?? OoDefaults.agentsAi6ctlFromPath,
    );
  }
  static final _agentOrigin = RegExp(
    r'^wss?:(//[A-Za-z0-9.\-]+(:[0-9]{1,5})?|//\[[0-9A-Fa-f:]+\](:[0-9]{1,5})?)?$',
  );

  /// Whether a web page may dial [url]: it is `ws:` or `wss:` and an entry names its scheme and
  /// host and port (an entry with no port names the scheme's own).
  bool allowsOrigin(Uri url) {
    if (url.scheme != 'ws' && url.scheme != 'wss') return false;
    for (final origin in origins) {
      if (origin == '${url.scheme}:') return true;
      final held = Uri.tryParse(origin);
      if (held == null || held.scheme != url.scheme) continue;
      if (held.host.toLowerCase() != url.host.toLowerCase()) continue;
      if (held.port == url.port) return true;
    }
    return false;
  }

  /// The values of `[oo.agents]` that the policy `default` reports, one finding each, for a page
  /// to show. The rules are the shipped `default`'s own (each expects the setting's default) and
  /// the note says what the value does; the rule file is not yet generated into the app, so these
  /// three stand where its `oo` section will.
  List<SettingFinding> get findings => [
    for (final origin in origins)
      if (origin == 'wss:' || origin == 'ws:')
        _ooFinding(
          'agents.origins',
          origin,
          'none',
          'A bare `$origin` lets a web page dial an agent at every host over $origin.',
        )
      else if (origin.startsWith('ws:'))
        _ooFinding(
          'agents.origins',
          origin,
          'none',
          'A web page dials `$origin` and the connection is not encrypted.',
        ),
    if (unverified)
      _ooFinding(
        'agents.unverified',
        'true',
        'false',
        'An agent that cannot prove who it is may connect.',
      ),
    if (ai6ctlFromPath)
      _ooFinding(
        'agents.ai6ctl_from_path',
        'true',
        'false',
        'The app runs the first `ai6ctl` found on `PATH` when `AI6CTL` names none.',
      ),
  ];
}

/// A finding of the `oo` section against the shipped `default` policy: its rule expects [expected].
SettingFinding _ooFinding(
  String key,
  String value,
  String expected,
  String note,
) => SettingFinding(
  policy: 'default',
  layer: 'install',
  section: 'oo',
  key: key,
  value: value,
  rule: SettingRule(expect: 'equal', value: expected),
  note: note,
);

/// `[oo.notices]`: each kind of notice is off until the person turns it on.
class NoticeChoices {
  const NoticeChoices({
    this.approvals = OoDefaults.noticesApprovals,
    this.answers = OoDefaults.noticesAnswers,
  });

  /// `approvals`: a step waits for the person's approval.
  final bool approvals;

  /// `answers`: Moneypenny has answered.
  final bool answers;

  @override
  bool operator ==(Object other) =>
      other is NoticeChoices &&
      other.approvals == approvals &&
      other.answers == answers;

  @override
  int get hashCode => Object.hash(approvals, answers);
}
