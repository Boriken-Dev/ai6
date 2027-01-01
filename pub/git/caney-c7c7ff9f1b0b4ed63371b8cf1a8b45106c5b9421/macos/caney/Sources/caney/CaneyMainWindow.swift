import AppKit

// The main window of an app that may live with none on the screen, in AppKit alone. The plug-in (`CaneyPlugin.swift`) carries its calls over the
// `caney/window` channel; Dart (`lib/src/windows/main_keeper.dart`) keeps the rules.

/// Hides, shows and raises a window, on the main thread.
public final class CaneyMainWindow: NSObject {
  private let wanted: () -> Void
  private weak var held: NSWindow?
  // The one the app took away.
  private weak var hidden: NSWindow?
  private var heldAlpha: CGFloat = 1
  // Whether the held one is to be minimised as its first frame comes, which would bring it back from there.
  private var minimizedThen = false
  // Whether the held one is on its way back from the Dock.
  private var fromDock = false
  // Whether it was ordered out already, AppKit being late to say that it is back.
  private var out = false
  // The one asked back from the Dock, until AppKit says that it is there. Asked twice, AppKit says so once and brings it a second time
  // later, after whatever was done with it then.
  private weak var coming: NSWindow?
  // One more at each hide, so that the patience of an earlier one does nothing.
  private var hides = 0

  // What tells that a held window has come to the screen.
  private static let comes = [
    NSWindow.didUpdateNotification, NSWindow.didBecomeKeyNotification, NSWindow.didChangeOcclusionStateNotification,
    NSWindow.didDeminiaturizeNotification,
  ]

  /// [wanted] is called as the person presses the app's icon in the Dock while the window is hidden. The app's delegate tells of it (`CaneyReopen`,
  /// `tool/new_app/AppDelegate.swift`): AppKit asks nobody else, and an app that is in front already does not become active by it.
  public init(wanted: @escaping () -> Void) {
    self.wanted = wanted
    super.init()
    NotificationCenter.default.addObserver(
      self, selector: #selector(reopened), name: Notification.Name("CaneyReopen"), object: nil)
    for name in [NSWindow.didDeminiaturizeNotification, NSWindow.willMiniaturizeNotification] {
      NotificationCenter.default.addObserver(self, selector: #selector(arrived), name: name, object: nil)
    }
  }

  deinit { NotificationCenter.default.removeObserver(self) }

  @objc private func reopened(_ note: Notification) {
    if hidden != nil { wanted() }
  }

  @objc private func arrived(_ note: Notification) {
    if note.object as? NSWindow === coming { coming = nil }
  }

  /// Flutter's engine orders a window to the front at its first frame, and asks nobody: the window is seen through until then, and is taken
  /// away as it comes.
  public func holdBack(_ window: NSWindow) {
    release()
    hidden = window
    held = window
    heldAlpha = window.alphaValue
    window.alphaValue = 0
    let centre = NotificationCenter.default
    for name in Self.comes {
      centre.addObserver(self, selector: #selector(changed), name: name, object: window)
    }
  }

  @objc private func changed(_ note: Notification) {
    // It has the keyboard before AppKit is done with bringing it back, which would show it once more.
    if !fromDock || note.name == NSWindow.didDeminiaturizeNotification { takeAway() }
  }

  private func takeAway() {
    guard let window = held, window.isVisible || out, !window.isMiniaturized else { return }
    window.orderOut(nil)
    let minimized = minimizedThen
    release()
    if minimized { minimize(window) }
  }

  // The patience with the hide numbered [asked] is over.
  private func waited(_ asked: Int) {
    guard asked == hides, fromDock, let window = held, !window.isMiniaturized else { return }
    if minimizedThen { return takeAway() }
    window.orderOut(nil)
    out = true
  }

  private func release() {
    minimizedThen = false
    fromDock = false
    out = false
    guard let window = held else { return }
    let centre = NotificationCenter.default
    for name in Self.comes {
      centre.removeObserver(self, name: name, object: window)
    }
    window.alphaValue = heldAlpha
    held = nil
  }

  public func show(_ window: NSWindow) {
    release()
    hidden = nil
    // On its way already: it only needs the keyboard.
    if isComing(window) { return window.makeKey() }
    if window.isMiniaturized { coming = window }
    // Brings one back from the Dock by itself.
    window.makeKeyAndOrderFront(nil)
  }

  // It is still minimised until AppKit says that it is there.
  private func isComing(_ window: NSWindow) -> Bool { coming === window && window.isMiniaturized }

  public func minimize(_ window: NSWindow) {
    // Hidden with nothing held: its first frame has been, as it has for one that was ordered out late.
    if (held === window && !out) || !(window.isVisible || window.isMiniaturized || hidden === window) {
      if held == nil { holdBack(window) }
      minimizedThen = true
      return
    }
    release()
    hidden = nil
    window.miniaturize(nil)
  }

  /// One that is not on the screen yet comes there with its first frame.
  public func hide(_ window: NSWindow) {
    guard window.isVisible || window.isMiniaturized || hidden === window else { return holdBack(window) }
    // One still on its way back from the Dock is minimised too: ordered out now, AppKit would show it again as it is done.
    if window.isMiniaturized {
      // Ordered out in the Dock it would stay there: it comes back seen through, and goes then.
      holdBack(window)
      fromDock = true
      if coming !== window {
        coming = window
        window.deminiaturize(nil)
      }
      hides += 1
      let asked = hides
      // A slow Mac does not always say that it is back. It is ordered out then, and stays seen through and listened to.
      DispatchQueue.main.asyncAfter(deadline: .now() + 3) { self.waited(asked) }
      return
    }
    minimizedThen = false
    hidden = window
    window.orderOut(nil)
  }

  /// [done] hears whether the window has the keyboard, within half a second.
  public func raise(_ window: NSWindow, done: @escaping (Bool) -> Void) {
    release()
    hidden = nil
    let asked = isComing(window)
    if window.isMiniaturized { coming = window }
    CaneyNotices.bringForward(window, coming: asked)
    look(at: window, times: 25, done)
  }

  private func look(at window: NSWindow, times: Int, _ done: @escaping (Bool) -> Void) {
    if NSApp.isActive && window.isKeyWindow { return done(true) }
    if times == 0 { return done(false) }
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.02) { self.look(at: window, times: times - 1, done) }
  }
}
