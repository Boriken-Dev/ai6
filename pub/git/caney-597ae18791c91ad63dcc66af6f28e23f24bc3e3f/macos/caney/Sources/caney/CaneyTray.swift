import AppKit

// The app's icon in the menu bar, in AppKit alone. The plug-in (`CaneyPlugin.swift`) carries its calls over the `caney/tray` channel; Dart
// (`lib/src/tray/`) keeps the rules, and makes the menu each time it opens.

/// One icon, on the main thread. A click opens the app, a click with the other button or with Control the menu.
public final class CaneyTray: NSObject, NSMenuDelegate {
  private let send: (String, Any?, @escaping (Any?) -> Void) -> Void
  private var item: NSStatusItem?
  private var opens = true
  // The icon's menu while it is open.
  private weak var open: NSMenu?

  /// [send] carries `opened`, `menu` (which answers with the lines) and `chosen` (a line's number).
  public init(send: @escaping (String, Any?, @escaping (Any?) -> Void) -> Void) {
    self.send = send
    super.init()
  }

  public func show(_ arguments: [String: Any]) {
    remove()
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    self.item = item
    opens = arguments["opens"] as? Bool ?? true
    item.button?.target = self
    item.button?.action = #selector(clicked)
    _ = item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
    look(arguments)
  }

  public func look(_ arguments: [String: Any]) {
    guard let button = item?.button else { return }
    let tooltip = arguments["tooltip"] as? String ?? ""
    button.toolTip = tooltip
    button.setAccessibilityLabel(tooltip)
    let image = NSImage(size: NSSize(width: 18, height: 18))
    for picture in arguments["pictures"] as? [[String: Any]] ?? [] {
      if let size = picture["size"] as? Int, let pixels = picture["pixels"] as? Data,
        let part = CaneyTray.picture(size: size, pixels: pixels)
      {
        image.addRepresentation(part)
      }
    }
    // The menu bar colours it: only where it is opaque counts.
    image.isTemplate = true
    button.image = image
  }

  static func picture(size: Int, pixels: Data) -> NSBitmapImageRep? {
    guard pixels.count == size * size * 4,
      let part = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bitmapFormat: .alphaNonpremultiplied, bytesPerRow: size * 4, bitsPerPixel: 32),
      let to = part.bitmapData
    else { return nil }
    pixels.copyBytes(to: to, count: pixels.count)
    part.size = NSSize(width: 18, height: 18)
    return part
  }

  public func remove() {
    if let item = item {
      item.menu?.cancelTracking()
      NSStatusBar.system.removeStatusItem(item)
    }
    item = nil
  }

  @objc private func clicked(_ sender: Any?) {
    let event = NSApp.currentEvent
    let other = event?.type == .rightMouseUp || event?.modifierFlags.contains(.control) == true
    if opens && !other { return send("opened", nil) { _ in } }
    send("menu", nil) { [weak self] answer in
      guard let self = self, let item = self.item, self.open == nil, let lines = answer as? [[String: Any]], !lines.isEmpty
      else { return }
      let menu = self.menu(lines)
      menu.delegate = self
      // With a menu of its own the item opens it where it belongs; without one again a click comes here.
      item.menu = menu
      // The menu holds the turn of the run loop it is opened in until it closes. This one is Flutter's own, in which nothing of
      // the app would go on; nor is it a block of the main queue, which would keep that waiting.
      RunLoop.main.perform(inModes: [.common]) { [weak self] in
        // By then the icon may be gone, a later click's menu in this one's place, or this one open.
        guard let self = self, self.item === item, item.menu === menu, self.open == nil else { return }
        item.button?.performClick(nil)
      }
    }
  }

  public func menuWillOpen(_ menu: NSMenu) { open = menu }

  public func menuDidClose(_ menu: NSMenu) {
    open = nil
    if item?.menu === menu { item?.menu = nil }
  }

  private func menu(_ lines: [[String: Any]]) -> NSMenu {
    let menu = NSMenu()
    menu.autoenablesItems = false
    for line in lines {
      if line["divider"] as? Bool == true {
        menu.addItem(.separator())
        continue
      }
      let entry = NSMenuItem(title: line["label"] as? String ?? "", action: #selector(chosen), keyEquivalent: "")
      entry.target = self
      entry.tag = line["id"] as? Int ?? 0
      entry.isEnabled = line["enabled"] as? Bool ?? true
      entry.state = line["checked"] as? Bool == true ? .on : .off
      if let children = line["children"] as? [[String: Any]] { entry.submenu = self.menu(children) }
      menu.addItem(entry)
    }
    return menu
  }

  @objc private func chosen(_ entry: NSMenuItem) { send("chosen", entry.tag) { _ in } }
}
