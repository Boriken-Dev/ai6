import 'package:flutter/widgets.dart';

import 'clipboard_system.dart';
import 'clipboard_types.dart';
import 'listen_io.dart';

ClipboardWatch get clipboardWatch => wholeClipboard.watch;

WholeClipboard clipboardOf(BuildContext context) => wholeClipboard;
