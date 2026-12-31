import AppKit
import ServiceManagement

// The app's start as the person signs in. The plug-in (`CaneyPlugin.swift`) carries its calls over the `caney/login` channel; Dart
// (`lib/src/login_start/`) keeps the rules.

/// `SMAppService` for the app itself, and whether this start was one at sign-in, on the main thread.
public final class CaneyLoginStart: NSObject {
  private var begun: Bool?
  private var waiting: [(Bool) -> Void] = []

  /// Made as the plug-in registers: the Apple event that started the app is there only while it launches.
  public override init() {
    super.init()
    read()
    if begun != nil { return }
    if NSRunningApplication.current.isFinishedLaunching {
      begun = false
      return
    }
    NotificationCenter.default.addObserver(
      self, selector: #selector(launched), name: NSApplication.didFinishLaunchingNotification, object: nil)
  }

  deinit { NotificationCenter.default.removeObserver(self) }

  private func read() {
    guard let event = NSAppleEventManager.shared().currentAppleEvent, event.eventID == AEEventID(kAEOpenApplication) else { return }
    let why = event.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))
    begun = why?.enumCodeValue == OSType(keyAELaunchedAsLogInItem)
  }

  @objc private func launched(_ note: Notification) {
    if begun == nil { read() }
    let answer = begun ?? false
    begun = answer
    waiting.forEach { $0(answer) }
    waiting = []
  }

  /// [done] hears it once the app has launched.
  public func wasBegun(_ done: @escaping (Bool) -> Void) {
    if let begun = begun { done(begun) } else { waiting.append(done) }
  }

  /// `on`, `off`, `offByPerson` or `notHere`.
  public static func state() -> String {
    guard #available(macOS 13.0, *) else { return "notHere" }
    switch SMAppService.mainApp.status {
    case .enabled: return "on"
    case .requiresApproval: return "offByPerson"
    default: return "off"
    }
  }

  /// What the system refuses shows in the state after.
  public static func set(_ on: Bool) {
    guard #available(macOS 13.0, *) else { return }
    if on { try? SMAppService.mainApp.register() } else { try? SMAppService.mainApp.unregister() }
  }
}
