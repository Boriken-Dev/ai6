import AppKit
import UserNotifications

// Notices through UNUserNotificationCenter, in AppKit alone (no Flutter here, so a plain program can test it over a stand-in centre:
// see `tool/desktop_test/macos_native/Notices.swift`). The plug-in (`CaneyPlugin.swift`) carries its calls over the `caney/notices`
// channel; Dart (`lib/src/notify/macos_notifier.dart`) keeps the rules of order, replacement and withdrawal.

/// UNUserNotificationCenter, as caney's notices need it. Completions may come on any thread.
public protocol CaneyNoticeCentre: AnyObject {
  /// The centre's delegate, which it holds weakly.
  var delegate: UNUserNotificationCenterDelegate? { get set }
  /// `UNAuthorizationStatus`, `alertSetting` (`UNNotificationSetting`) and `UNAlertStyle`, as raw values.
  func readSettings(_ done: @escaping (_ status: Int, _ alerts: Int, _ style: Int) -> Void)
  /// Asks the person for alerts and sounds.
  func requestAuthorization(_ done: @escaping (Error?) -> Void)
  func add(_ request: UNNotificationRequest, _ done: @escaping (Error?) -> Void)
  /// Takes the requests away, pending and delivered.
  func remove(_ identifiers: [String])
  /// The identifiers of the requests pending and delivered.
  func identifiers(_ done: @escaping ([String]) -> Void)
}

/// The process's own centre.
final class CaneySystemCentre: CaneyNoticeCentre {
  private let centre: UNUserNotificationCenter

  init(_ centre: UNUserNotificationCenter) { self.centre = centre }

  var delegate: UNUserNotificationCenterDelegate? {
    get { centre.delegate }
    set { centre.delegate = newValue }
  }

  func readSettings(_ done: @escaping (Int, Int, Int) -> Void) {
    centre.getNotificationSettings {
      done($0.authorizationStatus.rawValue, $0.alertSetting.rawValue, $0.alertStyle.rawValue)
    }
  }

  func requestAuthorization(_ done: @escaping (Error?) -> Void) {
    centre.requestAuthorization(options: [.alert, .sound]) { _, error in done(error) }
  }

  func add(_ request: UNNotificationRequest, _ done: @escaping (Error?) -> Void) {
    centre.add(request, withCompletionHandler: done)
  }

  func remove(_ identifiers: [String]) {
    centre.removePendingNotificationRequests(withIdentifiers: identifiers)
    centre.removeDeliveredNotifications(withIdentifiers: identifiers)
  }

  func identifiers(_ done: @escaping ([String]) -> Void) {
    let centre = self.centre
    centre.getDeliveredNotifications { delivered in
      centre.getPendingNotificationRequests { pending in
        done(delivered.map { $0.request.identifier } + pending.map { $0.identifier })
      }
    }
  }
}

private func onMain(_ work: @escaping () -> Void) {
  if Thread.isMainThread { work() } else { DispatchQueue.main.async(execute: work) }
}

/// The notices of one engine. Nothing touches the centre before the first call that needs it. Its calls are made on the main
/// thread and answer there; [send] carries `clicked` (`id`) and `settings` (as [settings] answers) to Dart, on the main thread,
/// and nothing once the app terminates.
///
/// It becomes the centre's delegate at the first show and keeps the delegate that was there: what is not caney's goes to that
/// one, as it would have. A delegate set after that one replaces it, and caney hears no click then.
public final class CaneyNotices: NSObject, UNUserNotificationCenterDelegate {
  /// The start of the identifier of each request caney adds: the app's own requests never begin with it.
  public static let prefix = "caney.notice:"

  /// Makes the centre at the first use, or says why there is none. A stand-in in the test app and the native checks.
  public static var makeCentre: () -> (centre: CaneyNoticeCentre?, reason: String?) = systemCentre

  /// The process's centre, when it is an application with a bundle identifier: `UNUserNotificationCenter.current()` raises an
  /// Objective-C exception, which ends the process, in one with none.
  public static func systemCentre() -> (centre: CaneyNoticeCentre?, reason: String?) {
    let bundle = Bundle.main
    guard bundle.bundleIdentifier != nil, bundle.bundleURL.pathExtension == "app" else {
      return (
        nil,
        "The process is not an application bundle with an identifier, which macOS needs to show notices."
      )
    }
    return (CaneySystemCentre(UNUserNotificationCenter.current()), nil)
  }

  private let send: (String, [String: Any]) -> Void
  private var made = false
  private var centre: CaneyNoticeCentre?
  private var reason: String?
  private var delegating = false
  private weak var previous: UNUserNotificationCenterDelegate?
  private var ended = false
  private var observers: [NSObjectProtocol] = []

  public init(send: @escaping (String, [String: Any]) -> Void) {
    self.send = send
    super.init()
    // The engine ends Dart as the app terminates.
    observers.append(
      NotificationCenter.default.addObserver(
        forName: NSApplication.willTerminateNotification, object: nil, queue: .main
      ) { [weak self] _ in self?.ended = true })
  }

  deinit {
    for observer in observers { NotificationCenter.default.removeObserver(observer) }
  }

  private func tell(_ method: String, _ arguments: [String: Any]) {
    onMain {
      if !self.ended { self.send(method, arguments) }
    }
  }

  private func use() -> CaneyNoticeCentre? {
    if !made {
      made = true
      (centre, reason) = Self.makeCentre()
      if centre != nil {
        // The centre tells nobody when the person changes the settings: they are read again as the app comes back.
        observers.append(
          NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
          ) { [weak self] _ in
            self?.settings { self?.tell("settings", $0) }
          })
      }
    }
    return centre
  }

  private func unavailable() -> [String: Any] {
    ["unavailable": reason ?? "There is no notification centre."]
  }

  /// `status`, `alerts` and `style`, or `unavailable` with the reason.
  public func settings(_ done: @escaping ([String: Any]) -> Void) {
    guard let centre = use() else { return done(unavailable()) }
    centre.readSettings { status, alerts, style in
      onMain { done(["status": status, "alerts": alerts, "style": style]) }
    }
  }

  /// Puts the question only while the person was not asked (`notDetermined`), then answers as [settings] does; `failed` with
  /// macOS' words when it would not put it (an app that is not signed, say). An error beside an answer of the person is the answer.
  public func ask(_ done: @escaping ([String: Any]) -> Void) {
    guard let centre = use() else { return done(unavailable()) }
    settings { first in
      guard first["status"] as? Int == UNAuthorizationStatus.notDetermined.rawValue else { return done(first) }
      centre.requestAuthorization { error in
        self.settings { now in
          if let error = error, now["status"] as? Int == UNAuthorizationStatus.notDetermined.rawValue {
            done(["failed": error.localizedDescription])
          } else {
            done(now)
          }
        }
      }
    }
  }

  /// Adds the request of the notice [id]; the same id replaces it. Answers nil, or why it was not added.
  public func show(id: String, title: String, body: String?, silent: Bool, _ done: @escaping (String?) -> Void) {
    guard let centre = use() else { return done(reason) }
    if !delegating {
      delegating = true
      let there = centre.delegate
      if there !== self {
        previous = there
        centre.delegate = self
      }
    }
    let content = UNMutableNotificationContent()
    content.title = title
    if let body = body { content.body = body }
    content.sound = silent ? nil : .default
    let request = UNNotificationRequest(identifier: Self.prefix + id, content: content, trigger: nil)
    centre.add(request) { error in onMain { done(error?.localizedDescription) } }
  }

  /// Takes the notice [id] away, pending or delivered.
  public func remove(id: String) {
    use()?.remove([Self.prefix + id])
  }

  /// Takes away every request of caney's, whichever run added it.
  public func forget(_ done: @escaping () -> Void) {
    guard let centre = use() else { return done() }
    centre.identifiers { identifiers in
      onMain {
        let ours = identifiers.filter { $0.hasPrefix(Self.prefix) }
        if !ours.isEmpty { centre.remove(ours) }
        done()
      }
    }
  }

  /// Brings [window] forward: the app unhidden and activated, the window deminiaturized, made key and ordered front.
  public static func bringForward(_ window: NSWindow, coming: Bool = false) {
    if NSApp.isHidden { NSApp.unhide(nil) }
    NSApp.activate(ignoringOtherApps: true)
    // One call brings a window back from the Dock. A second, or one for a window that is [coming] from there already, has AppKit bring
    // it once more after it has said that it is there.
    if coming { window.makeKey() } else { window.makeKeyAndOrderFront(nil) }
  }

  public func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
    withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    let identifier = notification.request.identifier
    onMain {
      // Whether a window is looked at is NotifyWhenAway's to decide, so caney's notice is shown even while the app is active.
      if identifier.hasPrefix(Self.prefix) { return done([.banner, .list, .sound]) }
      guard let previous = self.previous,
        previous.responds(
          to: #selector(UNUserNotificationCenterDelegate.userNotificationCenter(_:willPresent:withCompletionHandler:)))
      else { return done([]) }
      previous.userNotificationCenter?(center, willPresent: notification, withCompletionHandler: done)
    }
  }

  public func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler done: @escaping () -> Void
  ) {
    let identifier = response.notification.request.identifier
    onMain {
      if identifier.hasPrefix(Self.prefix) {
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
          self.tell("clicked", ["id": String(identifier.dropFirst(Self.prefix.count))])
        }
        return done()
      }
      guard let previous = self.previous,
        previous.responds(
          to: #selector(UNUserNotificationCenterDelegate.userNotificationCenter(_:didReceive:withCompletionHandler:)))
      else { return done() }
      previous.userNotificationCenter?(center, didReceive: response, withCompletionHandler: done)
    }
  }

  public func userNotificationCenter(
    _ center: UNUserNotificationCenter, openSettingsFor notification: UNNotification?
  ) {
    onMain {
      guard let previous = self.previous,
        previous.responds(to: #selector(UNUserNotificationCenterDelegate.userNotificationCenter(_:openSettingsFor:)))
      else { return }
      previous.userNotificationCenter?(center, openSettingsFor: notification)
    }
  }
}
