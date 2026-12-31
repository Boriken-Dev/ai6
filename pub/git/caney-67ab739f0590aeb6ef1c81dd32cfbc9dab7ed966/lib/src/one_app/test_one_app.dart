import 'dart:async';

import 'one_app.dart';

/// Stands in for the system in a test, from when it is made until [dispose]: `OneApp.claim` answers with [answer], or that this start is the first.
/// Without it a claim in `flutter test` is unguarded.
final class TestOneApp {
  TestOneApp({OneAppAnswer? answer}) {
    if (answerForTesting != null) {
      throw StateError('A TestOneApp is in place already.');
    }
    answerForTesting = () => answer ?? OneAppFirst.forTesting(_starts.stream);
  }

  final _starts = StreamController<SecondStart>();

  /// A later start of the app with [args]. It answers with what that start gets: that it was handed over, or was refused.
  Future<OneAppAnswer> start(
    List<String> args, {
    String folder = '/',
    String? token,
  }) {
    final answer = Completer<OneAppAnswer>();
    _starts.add(
      SecondStart(
        args: List.unmodifiable(args),
        folder: folder,
        token: token,
        take: () async {
          answer.complete(const OneAppHandedOver());
          return true;
        },
        refuse: (why) =>
            answer.complete(OneAppNotAnswering(OneAppTrouble.refused, why)),
      ),
    );
    return answer.future;
  }

  void dispose() => answerForTesting = null;
}
