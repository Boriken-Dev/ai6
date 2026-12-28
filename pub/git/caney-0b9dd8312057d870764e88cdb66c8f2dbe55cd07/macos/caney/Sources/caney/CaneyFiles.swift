import AppKit
import ImageIO

// Files dropped on and pasted into a Flutter view, in AppKit alone (no Flutter here, so a plain NSWindow can test it: see
// `tool/desktop_test/macos_native/main.swift`). Dart (`lib/src/files/macos_plugin.dart`) is called synchronously through a C
// function on the main thread, where Flutter runs Dart, so AppKit gets the exact operation at once.

/// Dart's answer to a drop view: key, kind (0 enter, 1 over, 2 leave, 3 drop, 4 closing), x and y in physical pixels from the
/// view's top left, the source's effects (1 copy, 2 move, 4 link), what the drag carries (0 nothing usable, 1 files with a path,
/// 2 files only promised), and at a drop the paths (UTF-8, each ended by a zero byte) and their length. The effect: 1 copy, 0 none.
public typealias CaneyDragCall = @convention(c) (
  Int64, Int32, Int64, Int64, Int32, Int32, UnsafePointer<UInt8>?, Int64
) -> Int32

/// The call of the Dart isolate running now. A view keeps the generation it was attached in, so after the isolate ended (a hot
/// restart) it calls nothing until the next isolate attaches it again. When the app terminates nothing is called any more: the
/// engine ends Dart on NSApplicationWillTerminate, and AppKit closes the windows left after it.
public enum CaneyDrops {
  private static let lock = NSLock()
  private static var current: CaneyDragCall?
  private static var counter: Int64 = 0
  private static var terminating: NSObjectProtocol?

  /// Takes [call] as Dart's and answers its token, the generation it starts, which [stop] takes.
  @discardableResult
  public static func start(_ call: CaneyDragCall) -> Int64 {
    lock.lock()
    defer { lock.unlock() }
    if terminating == nil {
      terminating = NotificationCenter.default.addObserver(
        forName: NSApplication.willTerminateNotification, object: nil, queue: nil
      ) { _ in
        lock.lock()
        defer { lock.unlock() }
        counter += 1
        current = nil
      }
    }
    counter += 1
    current = call
    return counter
  }

  /// Forgets the call that [token] started, unless another started since: the finalizer of an isolate that ended may run after
  /// the next isolate's start. May run on any thread.
  public static func stop(_ token: Int64) {
    lock.lock()
    defer { lock.unlock() }
    guard token == counter else { return }
    counter += 1
    current = nil
  }

  static var generation: Int64 {
    lock.lock()
    defer { lock.unlock() }
    return counter
  }

  static func call(in generation: Int64) -> CaneyDragCall? {
    lock.lock()
    defer { lock.unlock() }
    return generation == counter ? current : nil
  }
}

/// A view over a Flutter view that takes drags of files for it: transparent to the pointer, the size of what it covers, y
/// downwards.
public final class CaneyDropView: NSView {
  /// The key Dart's calls carry.
  public private(set) var key: Int64
  private var generation: Int64
  private var gone = false
  private var closingObserver: NSObjectProtocol?

  static let promisedTypes = Set(NSFilePromiseReceiver.readableDraggedTypes)
  static let types: [NSPasteboard.PasteboardType] =
    [.fileURL] + NSFilePromiseReceiver.readableDraggedTypes.map { NSPasteboard.PasteboardType($0) }

  init(key: Int64) {
    self.key = key
    generation = CaneyDrops.generation
    super.init(frame: .zero)
    registerForDraggedTypes(Self.types)
  }

  required init?(coder: NSCoder) {
    fatalError("CaneyDropView is made in code")
  }

  deinit {
    if let observer = closingObserver { NotificationCenter.default.removeObserver(observer) }
  }

  /// Puts a drop view over [host], or gives the one there [key]: 0, or 1 when another plug-in registered [host], a view in it or the
  /// Flutter view for drags (it is left alone).
  public static func attach(to host: NSView, key: Int64) -> Int32 {
    if let view = host.subviews.compactMap({ $0 as? CaneyDropView }).first {
      view.key = key
      view.generation = CaneyDrops.generation
      view.gone = false
      return 0
    }
    if registeredByAnother(host) { return 1 }
    let view = CaneyDropView(key: key)
    view.frame = host.bounds
    view.autoresizingMask = [.width, .height]
    host.addSubview(view, positioned: .above, relativeTo: nil)
    return 0
  }

  /// Takes the drop view away from [host]; it tells Dart nothing more.
  public static func detach(from host: NSView) {
    for view in host.subviews.compactMap({ $0 as? CaneyDropView }) {
      view.gone = true
      view.removeFromSuperview()
    }
  }

  // [host] and the views in it, the Flutter view among them, but not those inside the Flutter view (platform views). One of no size
  // is no destination: Flutter's text input view is an NSTextView of no size there.
  static func registeredByAnother(_ host: NSView) -> Bool {
    func takes(_ view: NSView) -> Bool {
      !(view is CaneyDropView) && !view.registeredDraggedTypes.isEmpty && view.bounds.width > 0
        && view.bounds.height > 0
    }
    return takes(host) || host.subviews.contains(where: takes)
  }

  public override var isFlipped: Bool { true }

  public override func hitTest(_ point: NSPoint) -> NSView? { nil }

  public override func viewDidMoveToWindow() {
    super.viewDidMoveToWindow()
    if let observer = closingObserver {
      NotificationCenter.default.removeObserver(observer)
      closingObserver = nil
    }
    guard let window = window else { return }
    closingObserver = NotificationCenter.default.addObserver(
      forName: NSWindow.willCloseNotification, object: window, queue: nil
    ) { [weak self] _ in
      guard let self = self, !self.gone else { return }
      _ = self.ask(4, nil)
      self.gone = true
    }
  }

  /// The files of [pasteboard] that have a path, file reference URLs resolved.
  public static func fileURLs(_ pasteboard: NSPasteboard) -> [URL] {
    let objects =
      pasteboard.readObjects(
        forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) ?? []
    return objects.compactMap { ($0 as? NSURL)?.filePathURL }
  }

  static func carries(_ pasteboard: NSPasteboard) -> Int32 {
    if pasteboard.canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) {
      return 1
    }
    if pasteboard.types?.contains(where: { promisedTypes.contains($0.rawValue) }) == true { return 2 }
    return 0
  }

  static func effects(_ mask: NSDragOperation) -> Int32 {
    (mask.contains(.copy) ? 1 : 0) | (mask.contains(.move) ? 2 : 0) | (mask.contains(.link) ? 4 : 0)
  }

  private func ask(_ kind: Int32, _ info: NSDraggingInfo?, paths: [String] = []) -> Int32 {
    guard !gone, let call = CaneyDrops.call(in: generation) else { return 0 }
    var x: Int64 = 0
    var y: Int64 = 0
    var allowed: Int32 = 0
    var carries: Int32 = 0
    if let info = info {
      let point = convert(info.draggingLocation, from: nil)
      let scale = window?.backingScaleFactor ?? 1
      x = Int64((point.x * scale).rounded())
      y = Int64((point.y * scale).rounded())
      allowed = Self.effects(info.draggingSourceOperationMask)
      if kind == 0 || kind == 3 { carries = Self.carries(info.draggingPasteboard) }
    }
    var bytes: [UInt8] = []
    for path in paths {
      bytes += Array(path.utf8)
      bytes.append(0)
    }
    let key = self.key
    return bytes.withUnsafeBufferPointer {
      call(key, kind, x, y, allowed, carries, $0.baseAddress, Int64($0.count))
    }
  }

  private static func operation(_ effect: Int32) -> NSDragOperation {
    effect & 1 != 0 ? .copy : []
  }

  public override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    Self.operation(ask(0, sender))
  }

  public override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
    Self.operation(ask(1, sender))
  }

  public override func draggingExited(_ sender: NSDraggingInfo?) {
    _ = ask(2, nil)
  }

  public override func draggingEnded(_ sender: NSDraggingInfo) {
    _ = ask(2, nil)
  }

  public override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { true }

  // Dart's onFiles may close the window, and take this view away, inside the call.
  public override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    withExtendedLifetime(self) {
      let urls = Self.fileURLs(sender.draggingPasteboard)
      // A sandboxed app reads a dropped file through the scope the drag gives; it stays open for the app's life, since the
      // file is read whenever the app asks.
      for url in urls { _ = url.startAccessingSecurityScopedResource() }
      return ask(3, sender, paths: urls.map { $0.path }) & 1 != 0
    }
  }
}

/// What a paste finds on a pasteboard.
public enum CaneyPasteboard {
  /// Files with a path, else a PNG, else a TIFF; written as Dart's `macContentsOf` reads it: the kind (0 nothing, 1 paths, 2 PNG,
  /// 3 TIFF), whether there is text, the length of the text (4 bytes, little-endian), the text in UTF-8, then the paths (each ended
  /// by a zero byte) or the picture. With files the text is given for Dart to judge, decomposed as the paths are; with a picture the
  /// picture is left out when there is text and [withText] is false.
  public static func read(_ pasteboard: NSPasteboard, withText: Bool) -> Data {
    let plain = pasteboard.string(forType: .string) ?? ""
    let hasText = !plain.isEmpty
    var kind: UInt8 = 0
    var text = ""
    var payload = Data()
    let urls = CaneyDropView.fileURLs(pasteboard)
    let types = pasteboard.types ?? []
    if !urls.isEmpty {
      kind = 1
      // Decomposed, as a file URL's path is, so that Dart, which compares bytes, finds a name written precomposed in it.
      text = plain.decomposedStringWithCanonicalMapping
      for url in urls {
        _ = url.startAccessingSecurityScopedResource()
        payload.append(contentsOf: Array(url.path.utf8))
        payload.append(0)
      }
    } else if types.contains(.png) || types.contains(.tiff) {
      let type: NSPasteboard.PasteboardType = types.contains(.png) ? .png : .tiff
      kind = type == .png ? 2 : 3
      if !hasText || withText {
        payload = pasteboard.data(forType: type) ?? Data()
        if payload.isEmpty { kind = 0 }
      }
    }
    let textBytes = Array(text.utf8)
    var out = Data([kind, hasText ? 1 : 0])
    let length = UInt32(textBytes.count)
    out.append(contentsOf: [
      UInt8(length & 0xFF), UInt8((length >> 8) & 0xFF), UInt8((length >> 16) & 0xFF),
      UInt8(length >> 24),
    ])
    out.append(contentsOf: textBytes)
    out.append(payload)
    return out
  }

  /// A PNG of the first picture in [tiff], or nil. ImageIO alone, so any thread may call it.
  public static func pngOf(tiff: Data) -> Data? {
    guard let source = CGImageSourceCreateWithData(tiff as CFData, nil),
      CGImageSourceGetCount(source) > 0
    else { return nil }
    let out = NSMutableData()
    guard let destination = CGImageDestinationCreateWithData(out, "public.png" as CFString, 1, nil)
    else { return nil }
    CGImageDestinationAddImageFromSource(destination, source, 0, nil)
    guard CGImageDestinationFinalize(destination) else { return nil }
    return out as Data
  }
}

// The C functions Dart calls. Their addresses go to Dart over the plug-in's channel (`CaneyFilesTable.functions`).

/// The pasteboard Dart names: `general` for the one of the whole session. No name is no pasteboard, never the general one.
func caneyPasteboard(_ name: UnsafePointer<CChar>?) -> NSPasteboard? {
  guard let name = name.map({ String(cString: $0) }), !name.isEmpty else { return nil }
  return name == "general" ? NSPasteboard.general : NSPasteboard(name: NSPasteboard.Name(name))
}

/// Copies [data] into memory of `malloc`, which Dart frees.
func caneyCopyOut(_ data: Data, _ length: UnsafeMutablePointer<Int64>?) -> UnsafeMutablePointer<UInt8>? {
  let memory = malloc(max(data.count, 1))!.assumingMemoryBound(to: UInt8.self)
  data.copyBytes(to: memory, count: data.count)
  length?.pointee = Int64(data.count)
  return memory
}

let caneyStart: @convention(c) (CaneyDragCall) -> Int64 = { CaneyDrops.start($0) }
// A NativeFinalizer's token is a pointer: here the number start answered.
let caneyStop: @convention(c) (UnsafeMutableRawPointer?) -> Void = {
  CaneyDrops.stop(Int64(Int(bitPattern: $0)))
}
let caneyMainThread: @convention(c) () -> Int32 = { Thread.isMainThread ? 1 : 0 }
let caneyRead:
  @convention(c) (UnsafePointer<CChar>?, Int32, UnsafeMutablePointer<Int64>?) -> UnsafeMutablePointer<
    UInt8
  >? = { name, withText, length in
    guard let pasteboard = caneyPasteboard(name) else { return nil }
    return caneyCopyOut(CaneyPasteboard.read(pasteboard, withText: withText != 0), length)
  }
let caneyPng:
  @convention(c) (UnsafePointer<UInt8>?, Int64, UnsafeMutablePointer<Int64>?) -> UnsafeMutablePointer<
    UInt8
  >? = { bytes, count, length in
    guard let bytes = bytes,
      let png = CaneyPasteboard.pngOf(tiff: Data(bytes: bytes, count: Int(count)))
    else { return nil }
    return caneyCopyOut(png, length)
  }

/// The functions Dart's `MacPluginCalls` takes, by name, as addresses.
public enum CaneyFilesTable {
  public static func functions(
    attach: @convention(c) (UnsafeMutableRawPointer?, Int64, Int64) -> Int32,
    detach: @convention(c) (UnsafeMutableRawPointer?, Int64) -> Void
  ) -> [String: Int] {
    [
      "start": unsafeBitCast(caneyStart, to: Int.self),
      "stop": unsafeBitCast(caneyStop, to: Int.self),
      "mainThread": unsafeBitCast(caneyMainThread, to: Int.self),
      "attach": unsafeBitCast(attach, to: Int.self),
      "detach": unsafeBitCast(detach, to: Int.self),
      "read": unsafeBitCast(caneyRead, to: Int.self),
      "png": unsafeBitCast(caneyPng, to: Int.self),
      "clipState": unsafeBitCast(caneyClipState, to: Int.self),
      "clipRead": unsafeBitCast(caneyClipRead, to: Int.self),
      "clipWrite": unsafeBitCast(caneyClipWrite, to: Int.self),
    ]
  }
}
