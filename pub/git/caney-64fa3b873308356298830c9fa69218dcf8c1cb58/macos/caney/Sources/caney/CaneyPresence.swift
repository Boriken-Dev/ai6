import AppKit
import CoreGraphics

// Whether the person is at the Mac, in AppKit alone. The plug-in (`CaneyPlugin.swift`) carries its calls over the `caney/presence` channel;
// Dart (`lib/src/presence/macos_person.dart`) keeps the rules.

/// Tells of a lock and a sleep between [listen] and [stop], on the main thread. The lock comes as distributed notifications that Apple does
/// not document. None of it asks the person for a permission.
public final class CaneyPresence: NSObject {
  private let send: (_ event: String, _ round: Int) -> Void
  private var round: Int?

  public init(send: @escaping (_ event: String, _ round: Int) -> Void) {
    self.send = send
    super.init()
  }

  deinit { silence() }

  /// The seconds since the last key or pointer of the person's session, whichever program had it.
  public static func idle() -> Double {
    // kCGAnyInputEventType.
    guard let any = CGEventType(rawValue: ~0) else { return -1 }
    return CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: any)
  }

  /// What holds now, in the words of the events: the screen is `locked`, this session was `left` for another person's.
  public static func now() -> [String] {
    let session = CGSessionCopyCurrentDictionary() as? [String: Any]
    var words: [String] = []
    if session?["CGSSessionScreenIsLocked"] as? Bool ?? false { words.append("locked") }
    // kCGSessionOnConsoleKey.
    if !(session?["kCGSSessionOnConsoleKey"] as? Bool ?? true) { words.append("left") }
    return words
  }

  /// Starts for [round], which each call of [send] names; one before it ends.
  public func listen(round: Int) {
    silence()
    self.round = round
    let centre = DistributedNotificationCenter.default()
    // AppKit holds distributed notifications back from an app that is not in front.
    centre.addObserver(
      self, selector: #selector(screenLocked), name: Notification.Name("com.apple.screenIsLocked"), object: nil,
      suspensionBehavior: .deliverImmediately)
    centre.addObserver(
      self, selector: #selector(screenUnlocked), name: Notification.Name("com.apple.screenIsUnlocked"), object: nil,
      suspensionBehavior: .deliverImmediately)
    let workspace = NSWorkspace.shared.notificationCenter
    workspace.addObserver(self, selector: #selector(willSleep), name: NSWorkspace.willSleepNotification, object: nil)
    workspace.addObserver(self, selector: #selector(didWake), name: NSWorkspace.didWakeNotification, object: nil)
    // Another person's session comes to the front, and this one's again.
    workspace.addObserver(self, selector: #selector(resigned), name: NSWorkspace.sessionDidResignActiveNotification, object: nil)
    workspace.addObserver(self, selector: #selector(became), name: NSWorkspace.sessionDidBecomeActiveNotification, object: nil)
    // The engine ends Dart as the app terminates.
    NotificationCenter.default.addObserver(
      self, selector: #selector(ending), name: NSApplication.willTerminateNotification, object: nil)
  }

  /// Ends the round, unless another has started since.
  public func stop(round: Int) {
    if self.round == round { silence() }
  }

  private func silence() {
    round = nil
    DistributedNotificationCenter.default().removeObserver(self)
    NSWorkspace.shared.notificationCenter.removeObserver(self)
    NotificationCenter.default.removeObserver(self)
  }

  private func tell(_ event: String) {
    if let round = round { send(event, round) }
  }

  @objc private func screenLocked(_ note: Notification) { tell("locked") }
  @objc private func screenUnlocked(_ note: Notification) { tell("unlocked") }
  @objc private func resigned(_ note: Notification) { tell("left") }
  @objc private func became(_ note: Notification) { tell("returned") }
  @objc private func willSleep(_ note: Notification) { tell("sleeping") }
  @objc private func didWake(_ note: Notification) { tell("woke") }
  @objc private func ending(_ note: Notification) { silence() }
}
