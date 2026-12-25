import 'package:flutter/foundation.dart';

import 'notify.dart';

/// The notifier of a platform that has no way yet.
AppNotifier createAppNotifier({
  required String appName,
  String? appId,
  String? appIcon,
}) => _UnavailableNotifier();

final class _UnavailableNotifier implements AppNotifier {
  final _leave = _Fixed();

  String get _why =>
      'Notices are not available on ${defaultTargetPlatform.name} yet.';

  String? _problem;

  @override
  ValueListenable<NotifyLeave> get leave => _leave;

  @override
  Future<NotifyLeave> ask() async {
    _problem = _why;
    return NotifyLeave.unavailable;
  }

  @override
  Future<bool> show(AppNotice notice) async {
    _problem = _why;
    return false;
  }

  @override
  void withdraw(String id) {}

  @override
  Stream<String> get opened => const Stream<String>.empty();

  @override
  String? get lastProblem => _problem;

  @override
  void dispose() {}
}

final class _Fixed implements ValueListenable<NotifyLeave> {
  @override
  NotifyLeave get value => NotifyLeave.unavailable;

  @override
  void addListener(VoidCallback listener) {}

  @override
  void removeListener(VoidCallback listener) {}
}

/// Nothing is left where nothing is shown.
void forgetNotices({required String appName, String? appId}) {}
