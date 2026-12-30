// Making or showing a native window draws a frame before the call returns (Windows), which Flutter's scheduler cannot do inside
// another frame.
import 'dart:async';

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

/// Whether a native window cannot draw its frame now: one is being drawn, or an app is in its first build, which is in no
/// frame and has views that are not ready for one.
bool get inFrame =>
    SchedulerBinding.instance.schedulerPhase != SchedulerPhase.idle ||
    WidgetsBinding.instance.rootElement == null;

/// Runs [work] as soon as the frame being drawn is over; only for where [inFrame] says one is.
void afterFrame(void Function() work) {
  final scheduler = SchedulerBinding.instance;
  // A microtask of the last part of a frame runs once the frame has ended.
  if (scheduler.schedulerPhase == SchedulerPhase.postFrameCallbacks) {
    scheduleMicrotask(work);
  } else {
    scheduler.addPostFrameCallback((_) => scheduleMicrotask(work));
  }
}
