import 'package:flutter/foundation.dart';

import 'attention_summary.dart';
import 'oo_shell.dart';

/// How many things wait for the person in a section: the items of the attention summary (the
/// one the bell counts) that name the section as where they are dealt with, whose condition is
/// current or could not be confirmed. A condition that has passed waits for nobody, and an item
/// that names no page is the bell's alone.
///
/// Green Ink counts what waits for a person (what the gateway says needs one), not every pending
/// request: a request that is only worth a look is not in its number.
///
/// The summary lists up to `[timeline] attention_items`; when it says it omitted some
/// ([AttentionSummary.omitted]), a section's count is of the items listed.
int attentionCountOf(AttentionSummary? summary, OoPage page) {
  if (summary == null) return 0;
  var count = 0;
  for (final entry in summary.open) {
    if (entry.route?.page != page) continue;
    if (page == OoPage.greenInk && entry.attention != Attention.needsPerson) {
      continue;
    }
    count++;
  }
  return count;
}

/// The count of [page] as a listenable, for a section's badge: it follows [board], which
/// changes when [summary] does.
ValueListenable<int> attentionCount(
  Listenable board,
  AttentionSummary? Function() summary,
  OoPage page,
) => _AttentionCount(board, summary, page);

class _AttentionCount extends ChangeNotifier implements ValueListenable<int> {
  _AttentionCount(this._board, this._summary, this._page);

  final Listenable _board;
  final AttentionSummary? Function() _summary;
  final OoPage _page;

  @override
  int get value => attentionCountOf(_summary(), _page);

  @override
  void addListener(VoidCallback listener) {
    if (!hasListeners) _board.addListener(notifyListeners);
    super.addListener(listener);
  }

  @override
  void removeListener(VoidCallback listener) {
    super.removeListener(listener);
    if (!hasListeners) _board.removeListener(notifyListeners);
  }
}
