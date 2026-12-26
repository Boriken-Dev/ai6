import AppKit

/// A pasteboard with contents of every kind: what is there, read and written. AppKit alone, as `CaneyFiles.swift`.
///
/// Contents go to and from Dart (`lib/src/files/macos_clipboard.dart`) as parts: the kind (1 byte), 1 for one left out for its size (1
/// byte), the length (8 bytes, little-endian), the bytes.
public enum CaneyClipboard {
  enum Part: UInt8 { case text, html, png, tiff, paths }

  /// The marks of nspasteboard.org: contents not to be shown or kept, and contents that are gone in a moment.
  static let privateTypes = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"]
    .map { NSPasteboard.PasteboardType($0) }

  static func isPrivate(_ types: [NSPasteboard.PasteboardType]) -> Bool {
    types.contains(where: privateTypes.contains)
  }

  /// The kinds there, one bit each (1 text, 2 HTML, 4 a picture, 8 files), and 16 for private; nothing is read for it.
  public static func kinds(_ pasteboard: NSPasteboard) -> Int32 {
    let types = pasteboard.types ?? []
    return (types.contains(.string) ? 1 : 0) | (types.contains(.html) ? 2 : 0)
      | (types.contains(.png) || types.contains(.tiff) ? 4 : 0) | (types.contains(.fileURL) ? 8 : 0)
      | (isPrivate(types) ? 16 : 0)
  }

  /// The kinds of [mask] that are there, each of [maxBytes] at most: 1 for private, then the parts. Private contents have none unless
  /// [alsoPrivate]. Nil when the pasteboard is changed again and again meanwhile: the mark and each kind are asked for one by
  /// one, and the program that copies may still add to them, with no other change count.
  public static func read(_ pasteboard: NSPasteboard, mask: Int32, maxBytes: Int64, alsoPrivate: Bool) -> Data? {
    for _ in 0..<3 {
      let before = pasteboard.changeCount
      let types = pasteboard.types
      let found = readOnce(pasteboard, mask: mask, maxBytes: maxBytes, alsoPrivate: alsoPrivate)
      if pasteboard.changeCount == before && pasteboard.types == types { return found }
    }
    return nil
  }

  private static func readOnce(_ pasteboard: NSPasteboard, mask: Int32, maxBytes: Int64, alsoPrivate: Bool) -> Data {
    let types = pasteboard.types ?? []
    let isPrivate = Self.isPrivate(types)
    var out = Data([isPrivate ? 1 : 0])
    if isPrivate && !alsoPrivate { return out }
    func add(_ part: Part, _ bytes: Data?) {
      guard let bytes = bytes, !bytes.isEmpty else { return }
      let tooLarge = Int64(bytes.count) > maxBytes
      out.append(contentsOf: [part.rawValue, tooLarge ? 1 : 0])
      withUnsafeBytes(of: UInt64(tooLarge ? 0 : bytes.count).littleEndian) { out.append(contentsOf: $0) }
      if !tooLarge { out.append(bytes) }
    }
    if mask & 1 != 0 { add(.text, pasteboard.string(forType: .string)?.data(using: .utf8)) }
    if mask & 2 != 0 { add(.html, pasteboard.string(forType: .html)?.data(using: .utf8)) }
    if mask & 4 != 0 {
      if types.contains(.png) {
        add(.png, pasteboard.data(forType: .png))
      } else if types.contains(.tiff) {
        add(.tiff, pasteboard.data(forType: .tiff))
      }
    }
    if mask & 8 != 0 {
      var paths = Data()
      for url in CaneyDropView.fileURLs(pasteboard) {
        _ = url.startAccessingSecurityScopedResource()
        paths.append(contentsOf: Array(url.path.utf8))
        paths.append(0)
      }
      add(.paths, paths)
    }
    return out
  }

  /// Puts [parts] there in place of what was, marked when [isPrivate]: the change count of these contents, or -1. What was there is as it
  /// was when [parts] are not whole, and gone when the pasteboard took none.
  public static func write(_ pasteboard: NSPasteboard, _ parts: Data, isPrivate: Bool) -> Int64 {
    let bytes = [UInt8](parts)
    let first = NSPasteboardItem()
    var items = [first]
    var at = 0
    while at < bytes.count {
      guard bytes.count - at >= 10, let part = Part(rawValue: bytes[at]) else { return -1 }
      let count = bytes[(at + 2)..<(at + 10)].reversed().reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
      at += 10
      guard count <= UInt64(bytes.count - at) else { return -1 }
      let body = Data(bytes[at..<(at + Int(count))])
      at += Int(count)
      switch part {
      case .text: first.setString(String(decoding: body, as: UTF8.self), forType: .string)
      case .html: first.setString(String(decoding: body, as: UTF8.self), forType: .html)
      case .png: first.setData(body, forType: .png)
      case .tiff: first.setData(body, forType: .tiff)
      case .paths:
        // An item for each file, as Finder does; the other kinds are on the first.
        for (index, path) in body.split(separator: 0).enumerated() {
          let item = index == 0 ? first : NSPasteboardItem()
          if index > 0 { items.append(item) }
          let url = URL(fileURLWithPath: String(decoding: path, as: UTF8.self))
          item.setString(url.absoluteString, forType: .fileURL)
        }
      }
    }
    guard !first.types.isEmpty else { return -1 }
    if isPrivate { first.setData(Data(), forType: privateTypes[0]) }
    let count = pasteboard.clearContents()
    return pasteboard.writeObjects(items) ? Int64(count) : -1
  }
}

/// The change count (-1 without a pasteboard), and the kinds where it is not [last] any more, else -1.
let caneyClipState:
  @convention(c) (UnsafePointer<CChar>?, Int64, UnsafeMutablePointer<Int64>?) -> Int32 = { name, last, count in
    guard let pasteboard = caneyPasteboard(name) else {
      count?.pointee = -1
      return -1
    }
    let now = Int64(pasteboard.changeCount)
    count?.pointee = now
    return now == last ? -1 : CaneyClipboard.kinds(pasteboard)
  }
let caneyClipRead:
  @convention(c) (UnsafePointer<CChar>?, Int32, Int64, Int32, UnsafeMutablePointer<Int64>?)
    -> UnsafeMutablePointer<UInt8>? = { name, mask, maxBytes, alsoPrivate, length in
      guard let pasteboard = caneyPasteboard(name) else { return nil }
      return CaneyClipboard.read(pasteboard, mask: mask, maxBytes: maxBytes, alsoPrivate: alsoPrivate != 0)
        .flatMap { caneyCopyOut($0, length) }
    }
let caneyClipWrite:
  @convention(c) (UnsafePointer<CChar>?, UnsafePointer<UInt8>?, Int64, Int32) -> Int64 = { name, parts, count, isPrivate in
    guard let pasteboard = caneyPasteboard(name), let parts = parts else { return -1 }
    return CaneyClipboard.write(pasteboard, Data(bytes: parts, count: Int(count)), isPrivate: isPrivate != 0)
  }
