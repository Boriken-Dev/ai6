import 'package:caney_core/measures.dart';
import 'package:material_ui/material_ui.dart';

import '../plots/plot_words.dart';
import '../shell/anywhere_key.dart';
import '../shell/layout.dart' show PanelPlacement;
import '../shell/notices.dart' show NoticeKind;
import '../shell/shell_words.dart';
import '../sign_in/model.dart' show SignInMethodKind, SignInStrings;
import '../windows/app_windows.dart' show WindowRefusal;
import 'words.dart';

/// caney's classes of words, saying what [AppWords] holds under `shell.`, `plot.` and `signin.`.
extension CaneyWords on AppWords {
  ShellWords get shell => _Shell(this);

  PlotWords get plots => _Plots(this);

  /// For `SignInScreen` and `SignInFlow`, which take their words as an argument.
  SignInStrings get signInStrings {
    String word(String key) => this('signin.$key');
    return SignInStrings(
      heading: word('heading'),
      account: word('account'),
      password: word('password'),
      code: word('code'),
      recoveryCode: word('recoveryCode'),
      submit: word('submit'),
      working: word('working'),
      signedIn: word('signedIn'),
      signingInAs: (account) => account.isEmpty
          ? word('continuing')
          : this('signin.signingInAs', {'account': account}),
      chooseMethod: word('chooseMethod'),
      waitMessage: word('waitMessage'),
      waitCountdown: (seconds) => count('signin.waitCountdown', seconds),
      waitOver: word('waitOver'),
      failed: word('failed'),
      certificateNote: word('certificateNote'),
      certificateButton: word('certificateButton'),
      certificateRetry: word('certificateRetry'),
      passkeyButton: word('passkeyButton'),
      passkeyUnavailable: word('passkeyUnavailable'),
      passkeyCancelled: word('passkeyCancelled'),
      passkeySite: word('passkeySite'),
      showPassword: word('showPassword'),
      hidePassword: word('hidePassword'),
      startAgain: word('startAgain'),
      proxyNote: word('proxyNote'),
      proxyButton: word('proxyButton'),
      negotiateNote: word('negotiateNote'),
      negotiateButton: word('negotiateButton'),
      certificateMethod: word('certificateMethod'),
      proxyMethod: word('proxyMethod'),
      negotiateMethod: word('negotiateMethod'),
      passkeyMethod: word('passkeyMethod'),
      loading: word('loading'),
      unreachable: word('unreachable'),
      retry: word('retry'),
      nothingSetUp: word('nothingSetUp'),
      notUsable: word('notUsable'),
      timeUp: word('timeUp'),
      setupAllowed: word('setupAllowed'),
      setupAction: word('setupAction'),
      setupAdministrator: word('setupAdministrator'),
      unknownReason: word('unknownReason'),
      continuing: word('continuing'),
      certificateMissing: word('certificateMissing'),
      accessKey: word('accessKey'),
      accountMethod: word('accountMethod'),
      showAccessKey: word('showAccessKey'),
      hideAccessKey: word('hideAccessKey'),
      signOutHeading: word('signOutHeading'),
      signingOut: word('signingOut'),
      signedOut: word('signedOut'),
      signOutFailed: word('signOutFailed'),
      refusal: (reason, method) => switch (reason) {
        'failed' => switch (method) {
          null => word('failed'),
          SignInMethodKind.password => word('refused.password'),
          SignInMethodKind.totp => word('refused.totp'),
          SignInMethodKind.recoveryCode => word('refused.recoveryCode'),
          SignInMethodKind.passkey => word('refused.passkey'),
          SignInMethodKind.certificate => word('refused.certificate'),
          SignInMethodKind.proxy => word('refused.proxy'),
          SignInMethodKind.negotiate => word('refused.negotiate'),
          SignInMethodKind.accessKey => word('refused.accessKey'),
          SignInMethodKind.account => word('refused.account'),
        },
        'ended' ||
        'not_offered' ||
        'too_many_attempts' ||
        'unavailable' ||
        'unreadable' ||
        'no_certificate' ||
        'certificate_expired' ||
        'certificate_not_enrolled' ||
        'disabled' ||
        'no_ticket' ||
        'ticket_not_sent' ||
        'ticket_refused' ||
        'server_unproven' => word(reason),
        _ => null,
      },
    );
  }
}

final class _Shell extends ShellWords {
  const _Shell(this.words);

  final AppWords words;

  String _word(String key, [Map<String, Object?> args = const {}]) =>
      words('shell.$key', args);
  String _count(String key, num n, [Map<String, Object?> args = const {}]) =>
      words.count('shell.$key', n, args);

  @override
  String get sections => _word('sections');
  @override
  String badge(int count) => _count('badge', count);
  @override
  String get resize => _word('resize');
  @override
  String get resizeHint => _word('resizeHint');
  @override
  String pixels(int count) => _count('pixels', count);
  @override
  String get paletteLabel => _word('paletteLabel');
  @override
  String get paletteHint => _word('paletteHint');
  @override
  String get paletteNothing => _word('paletteNothing');
  @override
  String get paletteSearching => _word('paletteSearching');
  @override
  String get paletteFailed => _word('paletteFailed');
  @override
  String get dismissNotice => _word('dismissNotice');
  @override
  String noticesWaiting(int count) => _count('noticesWaiting', count);
  @override
  String noticeKind(NoticeKind kind) => switch (kind) {
    NoticeKind.info => '',
    NoticeKind.success => _word('noticeSuccess'),
    NoticeKind.warning => _word('noticeWarning'),
    NoticeKind.error => _word('noticeError'),
  };
  @override
  String paletteResults(int count) => _count('paletteResults', count);
  @override
  String paletteFirst(int shown, int count) =>
      _word('paletteFirst', {'shown': shown, 'total': count});
  @override
  String withKeys(String what, String keys) =>
      _word('withKeys', {'what': what, 'keys': keys});
  @override
  String get more => _word('more');
  @override
  String get resizeSide => _word('resizeSide');
  @override
  String resizePanel(String title) => _word('resizePanel', {'title': title});
  @override
  String get panelWindow => _word('panelWindow');
  @override
  String get panelBack => _word('panelBack');
  @override
  String windowRefused(WindowRefusal? why) =>
      _word(why == WindowRefusal.blocked ? 'windowBlocked' : 'windowRefused');
  @override
  String get tryAgain => _word('tryAgain');
  @override
  String get closeDialog => _word('closeDialog');
  @override
  String choicePosition(int position, int total) =>
      _word('choicePosition', {'position': position, 'total': total});
  @override
  String get choiceScrollBack => _word('choiceScrollBack');
  @override
  String get choiceScrollForward => _word('choiceScrollForward');
  @override
  String get shortcutPress => _word('shortcutPress');
  @override
  String shortcutChange(String what, String keys) =>
      _word('shortcutChange', {'what': what, 'keys': keys});
  @override
  String shortcutReset(String keys) => _word('shortcutReset', {'keys': keys});
  @override
  String get shortcutUnusable => _word('shortcutUnusable');
  @override
  String shortcutKept(String keys, String what) =>
      _word('shortcutKept', {'keys': keys, 'what': what});
  @override
  String shortcutTaken(String keys, String what) =>
      _word('shortcutTaken', {'keys': keys, 'what': what});
  @override
  String shortcutTakeAway(String keys) =>
      _word('shortcutTakeAway', {'keys': keys});
  @override
  String get shortcutNone => _word('shortcutNone');
  @override
  String? shortcutAnywhere(AnywhereKey key) => switch (key.state) {
    AnywhereKeyState.on => switch (key.chosen) {
      final keys? => _word('anywhereChosen', {'keys': keys}),
      null => null,
    },
    AnywhereKeyState.taken => _word('anywhereTaken'),
    AnywhereKeyState.waiting => _word('anywhereWaiting'),
    AnywhereKeyState.refused => _word('anywhereRefused'),
    AnywhereKeyState.unusable => _word('anywhereUnusable'),
    AnywhereKeyState.notHere => _word('anywhereNotHere'),
  };
  @override
  String get linkOpen => _word('linkOpen');
  @override
  String get linkNewTab => _word('linkNewTab');
  @override
  String get linkNewWindow => _word('linkNewWindow');
  @override
  String get linkCopy => _word('linkCopy');
  @override
  String get linkNotCopied => _word('linkNotCopied');
  @override
  String get markdownShowAddress => _word('markdownShowAddress');
  @override
  String get markdownPicture => _word('markdownPicture');
  @override
  String get markdownCopyCode => _word('markdownCopyCode');
  @override
  String markdownFootnote(int number) =>
      _word('markdownFootnote', {'number': '$number'});
  @override
  String pictureTooLarge(int width, int height) =>
      _word('pictureTooLarge', {'width': '$width', 'height': '$height'});
  @override
  String pictureTooLargeFrames(int width, int height, int frames) => _word(
    'pictureTooLargeFrames',
    {'width': '$width', 'height': '$height', 'frames': '$frames'},
  );
  @override
  String get pictureTooManyBytes => _word('pictureTooManyBytes');
  @override
  String get pictureRefused => _word('pictureRefused');
  @override
  String get pictureFailed => _word('pictureFailed');
  @override
  String get pictureUnreadable => _word('pictureUnreadable');
  @override
  String get pictureNotAPicture => _word('pictureNotAPicture');
  @override
  String get pictureTooLargeToOpen => _word('pictureTooLargeToOpen');
  @override
  String get pictureDoesNotFit => _word('pictureDoesNotFit');
  @override
  String pictureShow(String name) => _word('pictureShow', {'name': name});
  @override
  String pictureRemove(String name) => _word('pictureRemove', {'name': name});
  @override
  String get copyCommand => _word('copyCommand');
  @override
  String get copy => _word('copy');
  @override
  String get copied => _word('copied');
  @override
  String get notCopied => _word('notCopied');
  @override
  String get openAddressAsk => _word('openAddressAsk');
  @override
  String get open => _word('open');
  @override
  String get cancel => _word('cancel');
  @override
  String get keepIt => _word('keepIt');
  @override
  String get fileThereAsk => _word('fileThereAsk');
  @override
  String get fileThereNote => _word('fileThereNote');
  @override
  String get fileThereNo => _word('fileThereNo');
  @override
  String get fileThereYes => _word('fileThereYes');
  @override
  String get partLoading => _word('partLoading');
  @override
  String get partFailed => _word('partFailed');
  @override
  String get partUpdated => _word('partUpdated');
  @override
  String get reloadPage => _word('reloadPage');
  @override
  String get search => _word('search');
  @override
  String get clearSearch => _word('clearSearch');
  @override
  String get closeSearch => _word('closeSearch');
  @override
  String get tableSort => _word('tableSort');
  @override
  String get filters => _word('filters');
  @override
  String filtersCount(int count) => _count('filtersCount', count);
  @override
  String get clearFilters => _word('clearFilters');
  @override
  String filterValue(String facet, String value) =>
      _word('filterValue', {'facet': facet, 'value': value});
  @override
  String removeFilterValue(String label) =>
      _word('removeFilterValue', {'label': label});
  @override
  String facetValueCount(String value, int count) =>
      _count('facetValueCount', count, {'value': value});
  @override
  String filteredRows(int shown, int total) =>
      _count('filteredRows', total, {'shown': shown});
  @override
  String tableSelectedCount(int count) => _count('tableSelectedCount', count);
  @override
  String tableHiddenSelection(int count) =>
      _count('tableHiddenSelection', count);
  @override
  String get clearTableSelection => _word('clearTableSelection');
  @override
  String get tableNoRows => _word('tableNoRows');
  @override
  String get tableNoMatches => _word('tableNoMatches');
  @override
  String get facetNothing => _word('facetNothing');
  @override
  String showMore(int count) => _count('showMore', count);
  @override
  String get showFewer => _word('showFewer');
  @override
  String hintAbout(String name) => _word('hintAbout', {'name': name});
  @override
  String briefArrow(String name, {required bool open}) =>
      _word(open ? 'briefLess' : 'briefMore', {'name': name});
  @override
  String get addressNotOpened => _word('addressNotOpened');
  @override
  String get addressNotWeb => _word('addressNotWeb');
  @override
  String get addressNamesUser => _word('addressNamesUser');
  @override
  String get addressRefused => _word('addressRefused');
  @override
  String get addressHostReads => _word('addressHostReads');

  @override
  String addressHostEnds(String end) => _word('addressHostEnds', {'end': end});

  @override
  String addressHost(String host) => _word('addressHost', {'host': host});

  @override
  String get addressNotRead => _word('addressNotRead');
  @override
  String get addressShownOnly => _word('addressShownOnly');
  @override
  String get copyRefused => _word('copyRefused');
  @override
  String secretShow(String name) => _word('secretShow', {'name': name});
  @override
  String secretHide(String name) => _word('secretHide', {'name': name});
  @override
  String secretCopy(String name) => _word('secretCopy', {'name': name});
  @override
  String secretHidden(String name) => _word('secretHidden', {'name': name});
  @override
  String get secretWaiting => _word('secretWaiting');
  @override
  String get secretRefused => _word('secretRefused');
  @override
  String get secretFailed => _word('secretFailed');
  @override
  String get secretNotCopied => _word('secretNotCopied');
  @override
  String secretCopied(Duration after) =>
      _word('secretCopied', {'time': words.span(after)});
  @override
  String secretCopiedIfFocused(Duration after) =>
      _word('secretCopiedIfFocused', {'time': words.span(after)});
  @override
  String get secretCopiedStays => _word('secretCopiedStays');
  @override
  String get secretClear => _word('secretClear');
  @override
  String get secretCleared => _word('secretCleared');
  @override
  String get selectAll => _word('selectAll');
  @override
  String selectRow(String? name) => name == null
      ? _word('selectRow')
      : _word('selectRowNamed', {'name': name});
  @override
  String sortedBy(String label, {required bool ascending}) => _word(
    ascending ? 'sortedAscending' : 'sortedDescending',
    {'label': label},
  );
  @override
  String tabPlace(int place, int count) =>
      _word('tabPlace', {'place': place, 'total': count});
  @override
  String tabMoved(String label, int place, int count) =>
      _word('tabMoved', {'label': label, 'place': place, 'total': count});
  @override
  String tabsMore(int count) => _count('tabsMore', count);
  @override
  String get tabAdd => _word('tabAdd');
  @override
  String get tabRename => _word('tabRename');
  @override
  String get tabClose => _word('tabClose');
  @override
  String tabMove({required bool right}) =>
      _word(right ? 'tabMoveRight' : 'tabMoveLeft');
  @override
  String get tabName => _word('tabName');
  @override
  String get menuLoading => _word('menuLoading');
  @override
  String get menuFailed => _word('menuFailed');
  @override
  String get menuEmpty => _word('menuEmpty');
  @override
  String treeRow(
    String name, {
    required int level,
    required int place,
    required int count,
    required bool? open,
  }) => [
    _word('treeRow', {
      'name': name,
      'level': level,
      'place': place,
      'total': count,
    }),
    if (open != null) _word(open ? 'treeRowOpen' : 'treeRowClosed'),
  ].join(', ');
  @override
  String treeArrow(String name, {required bool open}) =>
      _word(open ? 'treeArrowClose' : 'treeArrowOpen', {'name': name});
  @override
  String get treeOpen => _word('treeOpen');
  @override
  String treeFailed(Object reason) => _word('treeFailed', {'reason': reason});
  @override
  String get treeAgain => _word('treeAgain');
  @override
  String get treeNoMatch => _word('treeNoMatch');
  @override
  String get treePartly => _word('treePartly');
  @override
  String get findHint => _word('findHint');
  @override
  String get findNext => _word('findNext');
  @override
  String get findPrevious => _word('findPrevious');
  @override
  String get findClose => _word('findClose');
  @override
  String get findCase => _word('findCase');
  @override
  String findMatches(int at, int count, {bool more = false}) => count == 0
      ? _word('findNone')
      : _word(more ? 'findMatchesMore' : 'findMatches', {
          'at': at == 0 ? '–' : '$at',
          'total': count,
        });
  @override
  String get viewAs => _word('viewAs');
  @override
  String get viewPreview => _word('viewPreview');
  @override
  String get viewSource => _word('viewSource');
  @override
  String get viewTree => _word('viewTree');
  @override
  String get viewTable => _word('viewTable');
  @override
  String get viewChanges => _word('viewChanges');
  @override
  String get viewPicture => _word('viewPicture');
  @override
  String get viewDetails => _word('viewDetails');
  @override
  String get viewText => _word('viewText');
  @override
  String get viewCut => _word('viewCut');
  @override
  String get viewReadRest => _word('viewReadRest');
  @override
  String get viewEmpty => _word('viewEmpty');
  @override
  String get viewSelectAll => _word('viewSelectAll');
  @override
  String get viewCopyAll => _word('viewCopyAll');
  @override
  String get viewCopySelection => _word('viewCopySelection');
  @override
  String get viewWrap => _word('viewWrap');
  @override
  String get viewFollow => _word('viewFollow');
  @override
  String get viewContents => _word('viewContents');
  @override
  String get viewZoomIn => _word('viewZoomIn');
  @override
  String get viewZoomOut => _word('viewZoomOut');
  @override
  String get viewZoomFit => _word('viewZoomFit');
  @override
  String get viewZoomActual => _word('viewZoomActual');
  @override
  String get viewShowSource => _word('viewShowSource');
  @override
  String get viewCopyValue => _word('viewCopyValue');
  @override
  String get viewCopyPath => _word('viewCopyPath');
  @override
  String viewPartly(String read, String size) =>
      _word('viewPartly', {'read': read, 'size': size});
  @override
  String viewLine(int line, String text) =>
      _word('viewLine', {'line': line, 'text': text});
  @override
  String viewUnreadable(String format, String reason) =>
      _word('viewUnreadable', {'format': format, 'reason': reason});
  @override
  String viewTooLarge(String format) =>
      _word('viewTooLarge', {'format': format});
  @override
  String get viewTreeCut => _word('viewTreeCut');
  @override
  String viewTreeMore(int count) => _count('viewTreeMore', count);
  @override
  String viewRowsCut(int count) => _count('viewRowsCut', count);
  @override
  String viewColumnsCut(int count) => _count('viewColumnsCut', count);
  @override
  String get diffLabel => _word('diffLabel');
  @override
  String diffAdded(int line, String text) =>
      _word('diffAdded', {'line': line, 'text': text});
  @override
  String diffRemoved(int line, String text) =>
      _word('diffRemoved', {'line': line, 'text': text});
  @override
  String diffKept(int line, String text) =>
      _word('diffKept', {'line': line, 'text': text});
  @override
  String get diffBlank => _word('diffBlank');
  @override
  String diffAddedCount(int count) => _count('diffAddedCount', count);
  @override
  String diffRemovedCount(int count) => _count('diffRemovedCount', count);
  @override
  String get diffNone => _word('diffNone');
  @override
  String diffSame(int count) => _count('diffSame', count);
  @override
  String diffSkipped(int count) => _count('diffSkipped', count);
  @override
  String get diffTooLarge => _word('diffTooLarge');
  @override
  String get diffRough => _word('diffRough');
  @override
  String get diffCut => _word('diffCut');
  @override
  String get diffSpaces => _word('diffSpaces');
  @override
  String diffOnlyEnding(String from, String to) =>
      _word('diffOnlyEnding', {'from': from, 'to': to});
  @override
  String get diffNoLineEnd => _word('diffNoLineEnd');
  @override
  String get diffNoNewline => _word('diffNoNewline');
  @override
  String diffMore(int count) => _count('diffMore', count);
  @override
  String get diffUncounted => _word('diffUncounted');
  @override
  String get diffShowMore => _word('diffShowMore');
  @override
  String get diffNext => _word('diffNext');
  @override
  String get diffPrevious => _word('diffPrevious');
  @override
  String diffChange(int at, int count) =>
      _word('diffChange', {'at': at, 'total': count});
  @override
  String diffChanges(int count) => _count('diffChanges', count);
  @override
  String get diffNewFile => _word('diffNewFile');
  @override
  String get diffDeletedFile => _word('diffDeletedFile');
  @override
  String diffRenamed(String from, String to) =>
      _word('diffRenamed', {'from': from, 'to': to});
  @override
  String diffCopied(String from, String to) =>
      _word('diffCopied', {'from': from, 'to': to});
  @override
  String diffNames(String from, String to) =>
      _word('diffNames', {'from': from, 'to': to});
  @override
  String get openMenu => _word('openMenu');
  @override
  String get showControls => _word('showControls');
  @override
  String get terminal => _word('terminal');
  @override
  String get terminalCopy => _word('terminalCopy');
  @override
  String get terminalPaste => _word('terminalPaste');
  @override
  String get terminalSelectAll => _word('terminalSelectAll');
  @override
  String get terminalFind => _word('terminalFind');
  @override
  String get terminalFindOlder => _word('terminalFindOlder');
  @override
  String get terminalFindNewer => _word('terminalFindNewer');
  @override
  String get terminalFindClose => _word('terminalFindClose');
  @override
  String terminalMatches(int at, int count, {bool more = false}) => count == 0
      ? _word('terminalNotFound')
      : _word(more ? 'terminalMatchesMore' : 'terminalMatches', {
          'at': at,
          'total': count,
        });
  @override
  String get terminalLeave => _word('terminalLeave');
  @override
  String terminalLinesBefore(int count) => _count('terminalLinesBefore', count);
  @override
  String terminalArrow(AxisDirection to) => _word(switch (to) {
    AxisDirection.up => 'terminalUp',
    AxisDirection.down => 'terminalDown',
    AxisDirection.left => 'terminalLeft',
    AxisDirection.right => 'terminalRight',
  });
  @override
  String get terminalReset => _word('terminalReset');
  @override
  String get terminalBigger => _word('terminalBigger');
  @override
  String get terminalSmaller => _word('terminalSmaller');
  @override
  String get terminalNormalSize => _word('terminalNormalSize');
  @override
  String terminalOpenLink(String host) =>
      _word('terminalOpenLink', {'host': host});
  @override
  String get terminalCopyLink => _word('terminalCopyLink');
  @override
  String terminalLinkKeys({required bool apple}) =>
      _word(apple ? 'terminalLinkKeysApple' : 'terminalLinkKeys');
  @override
  String get terminalLinkRefused => _word('terminalLinkRefused');
  @override
  String terminalCopyAsked(int characters, {int lines = 1}) {
    final what = {'characters': _count('characters', characters)};
    return lines > 1
        ? _count('terminalCopyAskedLines', lines, what)
        : _word('terminalCopyAsked', what);
  }

  @override
  String get terminalAlways => _word('terminalAlways');
  @override
  String get terminalDont => _word('terminalDont');
  @override
  String get terminalCopiesOver => _word('terminalCopiesOver');
  @override
  String terminalPasteAsked(int lines) => _count('terminalPasteAsked', lines);
  @override
  String get terminalPasteUnasked => _word('terminalPasteUnasked');
  @override
  String get terminalTakesNothing => _word('terminalTakesNothing');
  @override
  String get terminalNothingToPaste => _word('terminalNothingToPaste');
  @override
  String get terminalPasteRefused => _word('terminalPasteRefused');
  @override
  String get terminalPasteLate => _word('terminalPasteLate');
  @override
  String get terminalCopyRefused => _word('terminalCopyRefused');
  @override
  String get panelMenu => _word('panelMenu');
  @override
  String get panelPlace => _word('panelPlace');
  @override
  String panelPlacement(PanelPlacement? placement) => _word(switch (placement) {
    null => 'placeAuto',
    PanelPlacement.side => 'placeSide',
    PanelPlacement.sheet => 'placeSheet',
    PanelPlacement.fullScreen => 'placeFullScreen',
    PanelPlacement.window => 'placeWindow',
    PanelPlacement.hidden => 'placeHidden',
  });
  @override
  String get panelFocus => _word('panelFocus');
  @override
  String get panelRestore => _word('panelRestore');
  @override
  String get panelClose => _word('panelClose');

  @override
  bool operator ==(Object other) => other is _Shell && other.words == words;

  @override
  int get hashCode => words.hashCode;
}

final class _Plots extends PlotWords {
  const _Plots(this.words);

  final AppWords words;

  String _word(String key, [Map<String, Object?> args = const {}]) =>
      words('plot.$key', args);

  @override
  String cell(String row, String column, String value) =>
      _word('cell', {'row': row, 'column': column, 'value': value});
  @override
  String point(String at, String value) =>
      _word('point', {'at': at, 'value': value});
  @override
  String between(String from, String to) =>
      _word('between', {'from': from, 'to': to});
  @override
  String get missing => _word('missing');
  @override
  String get gridHint => _word('gridHint');
  @override
  String get nextColumn => _word('nextColumn');
  @override
  String get previousColumn => _word('previousColumn');
  @override
  String get nextRow => _word('nextRow');
  @override
  String get previousRow => _word('previousRow');
  @override
  String get position => _word('position');
  @override
  String get rangeStart => _word('rangeStart');
  @override
  String get rangeEnd => _word('rangeEnd');
  @override
  String get seriesHint => _word('seriesHint');
  @override
  String get barsNone => _word('barsNone');
  @override
  String barsSummary(int count, String least, String greatest) => words.count(
    'plot.barsSummary',
    count,
    {'least': least, 'greatest': greatest},
  );
  @override
  String barsMissing(int count) => words.count('plot.barsMissing', count);
  @override
  String barsSeries(String name, String value) =>
      _word('barsSeries', {'name': name, 'value': value});
  @override
  String barsTotal(String value) => _word('barsTotal', {'value': value});
  @override
  String get barsHint => _word('barsHint');

  @override
  bool operator ==(Object other) => other is _Plots && other.words == words;

  @override
  int get hashCode => words.hashCode;
}
