import AppKit

// The quick window: small, over the others for a moment, in AppKit alone. The plug-in (`CaneyPlugin.swift`) carries its calls over the
// `caney/quick` channel; Dart (`lib/src/quick_window/`) keeps the rules.

/// Opens and closes a window of Flutter's as a quick one, on the main thread.
public final class CaneyQuickWindow {
  // Keeps the window's first frame, which Flutter shows, from the screen.
  private let first = CaneyMainWindow(wanted: {})
  // The program that was in front as it opened.
  private var before: NSRunningApplication?

  // The one that is open.
  private weak var opened: NSWindow?
  private let lost: () -> Void
  private var watch: NSObjectProtocol?

  /// [lost] is called as the one that is open loses the keyboard: Flutter tells its app nothing of that.
  public init(lost: @escaping () -> Void) {
    self.lost = lost
    watch = NotificationCenter.default.addObserver(forName: NSWindow.didResignKeyNotification, object: nil, queue: nil) { [weak self] news in
      guard let self = self, let window = self.opened, news.object as? NSWindow === window else { return }
      self.lost()
    }
  }

  deinit {
    if let watch = watch { NotificationCenter.default.removeObserver(watch) }
  }

  public func prepare(_ window: NSWindow) {
    // Still one with a title: AppKit gives the keyboard to no other. Nothing of it is drawn.
    window.styleMask = [.titled, .fullSizeContentView]
    window.titleVisibility = .hidden
    window.titlebarAppearsTransparent = true
    for button in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
      window.standardWindowButton(button)?.isHidden = true
    }
    window.isMovable = false
    window.level = .floating
    window.hidesOnDeactivate = false
    // On the desktop in use, over a program in full screen too, and in neither the window menu nor Cmd+`.
    window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary, .ignoresCycle, .transient]
    window.isExcludedFromWindowsMenu = true
    first.holdBack(window)
  }

  /// [done] hears whether the window has the keyboard, within half a second.
  public func open(_ window: NSWindow, size: NSSize, done: @escaping (Bool) -> Void) {
    if !NSApp.isActive {
      before = NSWorkspace.shared.frontmostApplication
    } else if !window.isVisible {
      before = nil
    }
    let pointer = NSEvent.mouseLocation
    let screen = NSScreen.screens.first { NSMouseInRect(pointer, $0.frame, false) } ?? NSScreen.main
    place(window, size: size, on: screen)
    opened = window
    first.raise(window, done: done)
  }

  public func resize(_ window: NSWindow, size: NSSize) {
    place(window, size: size, on: window.screen ?? NSScreen.main)
  }

  // As `quickFrame` in Dart, with the y axis upwards.
  private func place(_ window: NSWindow, size: NSSize, on screen: NSScreen?) {
    guard let area = screen?.visibleFrame else { return window.setContentSize(size) }
    let width = min(size.width, area.width)
    let height = min(size.height, area.height)
    let top = max(area.maxY - area.height / 5, area.minY + height)
    let content = NSRect(x: area.minX + (area.width - width) / 2, y: top - height, width: width, height: height)
    window.contentMinSize = content.size
    window.contentMaxSize = content.size
    window.setFrame(window.frameRect(forContentRect: content), display: true)
  }

  /// [done] is called once the app is no longer the one in front, where it gave that back: within half a second. A quick window that is
  /// opened next then sees the program it has to give back to, and the keyboard does not leave it late.
  public func close(_ window: NSWindow, giveBack: Bool, done: @escaping () -> Void) {
    let before = self.before
    self.before = nil
    if opened === window { opened = nil }
    first.hide(window)
    guard giveBack, let before = before, !before.isTerminated else { return done() }
    before.activate(options: [])
    left(times: 25, done)
  }

  private func left(times: Int, _ done: @escaping () -> Void) {
    if !NSApp.isActive || times == 0 { return done() }
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.02) { self.left(times: times - 1, done) }
  }
}
