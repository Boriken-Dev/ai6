import Carbon.HIToolbox
import Cocoa

// Keys that work in every program: Carbon's hot keys, which need no permission of the person's. The plug-in (`CaneyPlugin.swift`) carries its calls
// over the `caney/keys` channel; Dart (`lib/src/anywhere_keys/`) decides which keys may be asked for.

/// The app's hot keys, on the main thread.
public final class CaneyAnywhereKeys {
  private struct Wish: Equatable {
    let id: String
    let key: String
    let modifiers: UInt32
  }

  // 'cany', which tells the app's own hot keys from those of another library in it.
  private static let signature: OSType = 0x6361_6E79

  // Where a key is on every Apple keyboard, whatever the layout.
  private static let fixed: [String: Int] = [
    "Space": kVK_Space, "Enter": kVK_Return, "Backspace": kVK_Delete, "Delete": kVK_ForwardDelete, "Home": kVK_Home,
    "End": kVK_End, "Page Up": kVK_PageUp, "Page Down": kVK_PageDown, "Arrow Left": kVK_LeftArrow,
    "Arrow Right": kVK_RightArrow, "Arrow Up": kVK_UpArrow, "Arrow Down": kVK_DownArrow, "F1": kVK_F1, "F2": kVK_F2,
    "F3": kVK_F3, "F4": kVK_F4, "F5": kVK_F5, "F6": kVK_F6, "F7": kVK_F7, "F8": kVK_F8, "F9": kVK_F9, "F10": kVK_F10,
    "F11": kVK_F11, "F12": kVK_F12, "F13": kVK_F13, "F14": kVK_F14, "F15": kVK_F15, "F16": kVK_F16, "F17": kVK_F17,
    "F18": kVK_F18, "F19": kVK_F19, "F20": kVK_F20,
  ]

  // The numeric keypad's, which no laptop has, and the comma there on a Japanese keyboard.
  private static let keypad: Set<Int> = [
    kVK_ANSI_KeypadDecimal, kVK_ANSI_KeypadMultiply, kVK_ANSI_KeypadPlus, kVK_ANSI_KeypadClear, kVK_ANSI_KeypadDivide,
    kVK_ANSI_KeypadEnter, kVK_ANSI_KeypadMinus, kVK_ANSI_KeypadEquals, kVK_ANSI_Keypad0, kVK_ANSI_Keypad1, kVK_ANSI_Keypad2,
    kVK_ANSI_Keypad3, kVK_ANSI_Keypad4, kVK_ANSI_Keypad5, kVK_ANSI_Keypad6, kVK_ANSI_Keypad7, kVK_ANSI_Keypad8,
    kVK_ANSI_Keypad9, kVK_JIS_KeypadComma,
  ]

  // The row of digits, for a layout that types them with Shift alone, as the French one.
  private static let digits: [String: Int] = [
    "0": kVK_ANSI_0, "1": kVK_ANSI_1, "2": kVK_ANSI_2, "3": kVK_ANSI_3, "4": kVK_ANSI_4, "5": kVK_ANSI_5, "6": kVK_ANSI_6,
    "7": kVK_ANSI_7, "8": kVK_ANSI_8, "9": kVK_ANSI_9,
  ]

  private let send: (String, Any) -> Void
  private var wishes: [Wish] = []
  private var had: [String: (wish: Wish, code: UInt32, number: UInt32, key: EventHotKeyRef)] = [:]
  private var numbers: UInt32 = 0
  private var handler: EventHandlerRef?
  private var layout: NSObjectProtocol?

  /// [send] carries `pressed` (an id) and `changed` (`id`, `said`).
  public init(send: @escaping (String, Any) -> Void) {
    self.send = send
  }

  // Carbon keeps the keys, and a bare pointer to this object, for as long as the process lives.
  deinit {
    for each in had.values { UnregisterEventHotKey(each.key) }
    listen(false)
  }

  /// Has these keys and no others. Answers `on`, `taken` or `unusable` for each id.
  public func set(_ asked: [[String: Any]]) -> [String: String] {
    wishes = asked.compactMap { each in
      guard let id = each["id"] as? String, let key = each["key"] as? String else { return nil }
      var modifiers = 0
      if each["control"] as? Bool == true { modifiers |= controlKey }
      if each["option"] as? Bool == true { modifiers |= optionKey }
      if each["shift"] as? Bool == true { modifiers |= shiftKey }
      if each["command"] as? Bool == true { modifiers |= cmdKey }
      return Wish(id: id, key: key, modifiers: UInt32(modifiers))
    }
    listen(!wishes.isEmpty)
    return settle()
  }

  private func settle() -> [String: String] {
    let codes = CaneyAnywhereKeys.codes(of: Set(wishes.map { $0.key }))
    for (id, each) in had where !wishes.contains(each.wish) || codes[each.wish.key] != each.code {
      UnregisterEventHotKey(each.key)
      had[id] = nil
    }
    var answers: [String: String] = [:]
    for wish in wishes {
      if had[wish.id] != nil {
        answers[wish.id] = "on"
        continue
      }
      guard let code = codes[wish.key] else {
        answers[wish.id] = "unusable"
        continue
      }
      numbers += 1
      var key: EventHotKeyRef?
      let status = RegisterEventHotKey(
        code, wish.modifiers, EventHotKeyID(signature: CaneyAnywhereKeys.signature, id: numbers),
        GetApplicationEventTarget(), OptionBits(kEventHotKeyExclusive), &key)
      if status == noErr, let key = key {
        had[wish.id] = (wish, code, numbers, key)
        answers[wish.id] = "on"
      } else {
        answers[wish.id] = status == OSStatus(eventHotKeyExistsErr) ? "taken" : "unusable"
      }
    }
    return answers
  }

  private func listen(_ on: Bool) {
    if on == (handler != nil) { return }
    if let handler = handler {
      RemoveEventHandler(handler)
      self.handler = nil
      if let layout = layout { DistributedNotificationCenter.default().removeObserver(layout) }
      layout = nil
      return
    }
    var kind = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
    InstallEventHandler(
      GetApplicationEventTarget(),
      { _, event, own in
        guard let event = event, let own = own else { return OSStatus(eventNotHandledErr) }
        var pressed = EventHotKeyID()
        let status = GetEventParameter(
          event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
          MemoryLayout<EventHotKeyID>.size, nil, &pressed)
        guard status == noErr, pressed.signature == CaneyAnywhereKeys.signature else { return OSStatus(eventNotHandledErr) }
        Unmanaged<CaneyAnywhereKeys>.fromOpaque(own).takeUnretainedValue().pressed(pressed.id)
        return noErr
      }, 1, &kind, Unmanaged.passUnretained(self).toOpaque(), &handler)
    // Another layout may have the letters on other keys.
    layout = DistributedNotificationCenter.default().addObserver(
      forName: NSNotification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String), object: nil, queue: .main
    ) { [weak self] _ in
      guard let self = self else { return }
      for (id, said) in self.settle() { self.send("changed", ["id": id, "said": said]) }
    }
  }

  private func pressed(_ number: UInt32) {
    for (id, each) in had where each.number == number { return send("pressed", id) }
  }

  /// The codes of [keys]: a letter, a digit or a mark is where the layout types it, off the numeric keypad.
  private static func codes(of keys: Set<String>) -> [String: UInt32] {
    var codes: [String: UInt32] = [:]
    var typed = Set<String>()
    for key in keys {
      if let code = fixed[key] { codes[key] = UInt32(code) } else if key.count == 1 { typed.insert(key) }
    }
    if typed.isEmpty { return codes }
    // A layout without Latin letters gives way to the one with them that the person used last.
    for source in [TISCopyCurrentKeyboardLayoutInputSource(), TISCopyCurrentASCIICapableKeyboardLayoutInputSource()] {
      guard let source = source?.takeRetainedValue(),
        let raw = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData)
      else { continue }
      let data = Unmanaged<CFData>.fromOpaque(raw).takeUnretainedValue() as Data
      data.withUnsafeBytes { bytes in
        guard let layout = bytes.bindMemory(to: UCKeyboardLayout.self).baseAddress else { return }
        for code in UInt16(0)..<128 where !keypad.contains(Int(code)) {
          var dead: UInt32 = 0
          var length = 0
          var characters = [UniChar](repeating: 0, count: 4)
          let status = UCKeyTranslate(
            layout, code, UInt16(kUCKeyActionDown), 0, UInt32(LMGetKbdType()), OptionBits(kUCKeyTranslateNoDeadKeysMask),
            &dead, characters.count, &length, &characters)
          guard status == noErr, length == 1 else { continue }
          let key = String(utf16CodeUnits: characters, count: 1).uppercased()
          if typed.contains(key), codes[key] == nil { codes[key] = UInt32(code) }
        }
      }
    }
    for key in typed where codes[key] == nil {
      if let code = digits[key] { codes[key] = UInt32(code) }
    }
    return codes
  }
}
