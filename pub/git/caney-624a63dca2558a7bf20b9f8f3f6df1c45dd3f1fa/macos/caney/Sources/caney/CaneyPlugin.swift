import Cocoa
import FlutterMacOS

/// caney's macOS plug-in: passkeys (`caney/passkeys`), files dropped and pasted (`caney/files`) and notices (`caney/notices`).
public final class CaneyPlugin: NSObject, FlutterPlugin {
  public static func register(with registrar: FlutterPluginRegistrar) {
    CaneyPasskeysPlugin.register(with: registrar)
    registerNotices(registrar.messenger)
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
