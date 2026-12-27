import 'dart:io';

import 'keep_awake_system.dart';
import 'linux_awake.dart';
import 'macos_awake.dart';
import 'win32_awake.dart';

/// Windows' power requests, the power assertions of macOS and `org.freedesktop.ScreenSaver` on Linux; no way elsewhere.
final AwakeSystem platformAwake = Platform.isWindows
    ? Win32Awake()
    : Platform.isMacOS
    ? MacAwake()
    : Platform.isLinux
    ? LinuxAwake()
    : const NoAwake();
