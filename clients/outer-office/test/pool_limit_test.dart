import 'package:flutter_test/flutter_test.dart';
import 'package:outer_office/pools/pools_page.dart';
import 'package:outer_office/shell/oo_freshness.dart';

PoolAccountSummary _limited(double? until) => PoolAccountSummary(
  pool: 'team',
  account: 'alpha',
  handler: 'claude',
  kind: 'claude-oauth-token',
  active: const [],
  windows: const [],
  limitedUntil: until,
  tokensToday: 0,
);

/// What an account's limit says is true of the time it names: a time that has passed is not one
/// it is "back in".
void main() {
  final now = DateTime.utc(2026, 12, 25, 12);
  final seconds = now.millisecondsSinceEpoch / 1000;
  setUp(() => ooClock = () => now);
  tearDown(() => ooClock = DateTime.now);

  test('a limit still to come says when it is back', () {
    final account = _limited(seconds + 7200);
    expect(account.isLimited, isTrue);
    expect(account.limitedLabel, 'Limited, back in 2 h');
  });

  test('a limit that has passed says it ended, not that it is back', () {
    final account = _limited(seconds - 86400);
    expect(account.isLimited, isFalse);
    expect(account.limitedLabel, 'Limit ended 1 d ago');
  });

  test('an account with no limit says nothing', () {
    final account = _limited(null);
    expect(account.isLimited, isFalse);
    expect(account.limitedLabel, isNull);
  });
}
