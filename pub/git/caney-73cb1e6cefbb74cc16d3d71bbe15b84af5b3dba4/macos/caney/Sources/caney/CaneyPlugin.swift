import Cocoa
import FlutterMacOS

/// caney's macOS plug-in: passkeys (`caney/passkeys`), files dropped and pasted (`caney/files`), notices (`caney/notices`),
/// whether the person is there (`caney/presence`), the main window (`caney/window`), the icon in the menu bar (`caney/tray`), keys that work
/// in every program (`caney/keys`), the quick window (`caney/quick`) and the start at sign-in (`caney/login`).
public final class CaneyPlugin: NSObject, FlutterPlugin {
  public static func register(with registrar: FlutterPluginRegistrar) {
    CaneyPasskeysPlugin.register(with: registrar)
    registerNotices(registrar.messenger)
    registerPresence(registrar.messenger)
    registerMainWindow(registrar.messenger)
    registerTray(registrar.messenger)
    registerAnywhereKeys(registrar.messenger)
    registerQuickWindow(registrar.messenger)
    registerLoginStart(registrar.messenger)
    let channel = FlutterMethodChannel(name: "caney/files", binaryMessenger: registrar.messenger)
    channel.setMethodCallHandler { call, result in
      guard call.method == "functions" else {
        result(FlutterMethodNotImplemented)
        return
      }
      result(CaneyFilesTable.functions(attach: caneyAttach, detach: caneyDetach))
    }
  }
}

/// The `caney/notices` channel over [CaneyNotices]: `settings`, `ask`, `show` (`id`, `title`, `body`, `silent`), `remove` (`id`),
/// `forget` and `front` (`window`, the address of an NSWindow that Dart found with the engine's `InternalFlutter_Window_GetHandle`).
/// Registering touches no centre. After a hot restart the plug-in's calls (`clicked`, `settings`) reach the handler the isolate
/// running then has set, if any: none reaches the isolate that ended.
func registerNotices(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/notices", binaryMessenger: messenger)
  let notices = CaneyNotices(send: { channel.invokeMethod($0, arguments: $1) })
  channel.setMethodCallHandler { call, result in
    let arguments = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "settings":
      notices.settings { result($0) }
    case "ask":
      notices.ask { result($0) }
    case "show":
      guard let id = arguments["id"] as? String, let title = arguments["title"] as? String else {
        return result(FlutterError(code: "arguments", message: "id and title are required.", details: nil))
      }
      notices.show(
        id: id, title: title, body: arguments["body"] as? String, silent: arguments["silent"] as? Bool ?? false
      ) { failure in
        result(failure.map { FlutterError(code: "failed", message: $0, details: nil) })
      }
    case "remove":
      if let id = arguments["id"] as? String { notices.remove(id: id) }
      result(nil)
    case "forget":
      notices.forget { result(nil) }
    case "front":
      guard let address = arguments["window"] as? Int, let pointer = UnsafeMutableRawPointer(bitPattern: address) else {
        return result(FlutterError(code: "arguments", message: "No window.", details: nil))
      }
      CaneyNotices.bringForward(Unmanaged<NSWindow>.fromOpaque(pointer).takeUnretainedValue())
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The `caney/presence` channel over [CaneyPresence]: `idle` (seconds), `listen` (a round's number; answers with
/// the events that hold already) and `stop` (its number). The plug-in calls `told` (`round`, `event`).
func registerPresence(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/presence", binaryMessenger: messenger)
  let presence = CaneyPresence(send: { channel.invokeMethod("told", arguments: ["event": $0, "round": $1]) })
  channel.setMethodCallHandler { call, result in
    switch call.method {
    case "idle":
      result(CaneyPresence.idle())
    case "listen":
      guard let round = call.arguments as? Int else {
        return result(FlutterError(code: "arguments", message: "No round.", details: nil))
      }
      presence.listen(round: round)
      result(CaneyPresence.now())
    case "stop":
      if let round = call.arguments as? Int { presence.stop(round: round) }
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The `caney/window` channel over [CaneyMainWindow]: `holdBack`, `show`, `minimize`, `hide` and `raise` (which answers whether the window has the
/// keyboard), each with the address of an NSWindow. The plug-in calls `wanted`.
func registerMainWindow(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/window", binaryMessenger: messenger)
  let main = CaneyMainWindow(wanted: { channel.invokeMethod("wanted", arguments: nil) })
  channel.setMethodCallHandler { call, result in
    guard let address = call.arguments as? Int, let pointer = UnsafeMutableRawPointer(bitPattern: address) else {
      return result(FlutterError(code: "arguments", message: "No window.", details: nil))
    }
    let window = Unmanaged<NSWindow>.fromOpaque(pointer).takeUnretainedValue()
    switch call.method {
    case "holdBack":
      main.holdBack(window)
      result(nil)
    case "show":
      main.show(window)
      result(nil)
    case "minimize":
      main.minimize(window)
      result(nil)
    case "hide":
      main.hide(window)
      result(nil)
    case "raise":
      main.raise(window) { result($0) }
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The `caney/tray` channel over [CaneyTray]: `show` and `look` (`tooltip`, `pictures` of a `size` and RGBA `pixels` each; `opens`) and
/// `remove`. The plug-in calls `opened`, `menu` and `chosen`.
func registerTray(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/tray", binaryMessenger: messenger)
  let tray = CaneyTray(send: { method, arguments, answer in
    channel.invokeMethod(method, arguments: arguments, result: answer)
  })
  channel.setMethodCallHandler { call, result in
    var arguments = call.arguments as? [String: Any] ?? [:]
    arguments["pictures"] = (arguments["pictures"] as? [[String: Any]])?.map { picture -> [String: Any] in
      ["size": picture["size"] ?? 0, "pixels": (picture["pixels"] as? FlutterStandardTypedData)?.data ?? Data()]
    }
    switch call.method {
    case "show":
      tray.show(arguments)
      result(nil)
    case "look":
      tray.look(arguments)
      result(nil)
    case "remove":
      tray.remove()
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The `caney/keys` channel over [CaneyAnywhereKeys]: `set` (a list of `id`, `key`, `control`, `option`, `shift` and `command`), which answers with
/// what became of each id. The plug-in calls `pressed` and `changed`.
func registerAnywhereKeys(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/keys", binaryMessenger: messenger)
  let keys = CaneyAnywhereKeys(send: { channel.invokeMethod($0, arguments: $1) })
  channel.setMethodCallHandler { call, result in
    guard call.method == "set" else { return result(FlutterMethodNotImplemented) }
    result(keys.set(call.arguments as? [[String: Any]] ?? []))
  }
}

/// The `caney/quick` channel over [CaneyQuickWindow]: `prepare`, `open` (which answers whether the window has the keyboard) and `resize` with a
/// `width` and a `height`, and `close` with `giveBack` (which answers once the app is no longer in front); each with a `window`, the address of an NSWindow. It calls `lost` as the open one loses the
/// keyboard.
func registerQuickWindow(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/quick", binaryMessenger: messenger)
  let quick = CaneyQuickWindow(lost: { channel.invokeMethod("lost", arguments: nil) })
  channel.setMethodCallHandler { call, result in
    let arguments = call.arguments as? [String: Any] ?? [:]
    guard let address = arguments["window"] as? Int, let pointer = UnsafeMutableRawPointer(bitPattern: address) else {
      return result(FlutterError(code: "arguments", message: "No window.", details: nil))
    }
    let window = Unmanaged<NSWindow>.fromOpaque(pointer).takeUnretainedValue()
    let size = NSSize(width: arguments["width"] as? Double ?? 0, height: arguments["height"] as? Double ?? 0)
    switch call.method {
    case "prepare":
      quick.prepare(window)
      result(nil)
    case "open":
      quick.open(window, size: size) { result($0) }
    case "resize":
      quick.resize(window, size: size)
      result(nil)
    case "close":
      quick.close(window, giveBack: arguments["giveBack"] as? Bool ?? false) { result(nil) }
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The `caney/login` channel over [CaneyLoginStart]: `state`, `set` (on or off) and `begun`.
func registerLoginStart(_ messenger: FlutterBinaryMessenger) {
  let channel = FlutterMethodChannel(name: "caney/login", binaryMessenger: messenger)
  let login = CaneyLoginStart()
  channel.setMethodCallHandler { call, result in
    switch call.method {
    case "state":
      result(CaneyLoginStart.state())
    case "set":
      CaneyLoginStart.set(call.arguments as? Bool ?? false)
      result(nil)
    case "begun":
      login.wasBegun { result($0) }
    default:
      result(FlutterMethodNotImplemented)
    }
  }
}

/// The view of the Flutter view [viewId] in [window]: its controller is the window's, or one inside it.
func caneyFlutterHost(_ window: UnsafeMutableRawPointer?, _ viewId: Int64) -> NSView? {
  guard let window = window else { return nil }
  let nsWindow = Unmanaged<NSWindow>.fromOpaque(window).takeUnretainedValue()
  func find(_ controller: NSViewController?) -> FlutterViewController? {
    guard let controller = controller else { return nil }
    if let flutter = controller as? FlutterViewController, flutter.viewIdentifier == viewId {
      return flutter
    }
    for child in controller.children {
      if let found = find(child) { return found }
    }
    return nil
  }
  guard let controller = find(nsWindow.contentViewController), controller.isViewLoaded else {
    return nil
  }
  return controller.view
}

let caneyAttach: @convention(c) (UnsafeMutableRawPointer?, Int64, Int64) -> Int32 = {
  window, viewId, key in
  guard let host = caneyFlutterHost(window, viewId) else { return 2 }
  return CaneyDropView.attach(to: host, key: key)
}

let caneyDetach: @convention(c) (UnsafeMutableRawPointer?, Int64) -> Void = { window, viewId in
  if let host = caneyFlutterHost(window, viewId) { CaneyDropView.detach(from: host) }
}
