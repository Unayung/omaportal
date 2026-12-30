import UIKit

/// The protocol has the numbers of a Mac's keys.
enum Keys {
    static let shift = 1, control = 2, option = 4, command = 8
    static let h = 4, q = 12, w = 13, m = 46, grave = 50, f4 = 118
    static let v = 9, returns = 36, tab = 48, space = 49, delete = 51, escape = 53
    static let left = 123, right = 124, down = 125, up = 126

    static func flags(_ flags: UIKeyModifierFlags) -> Int {
        (flags.contains(.shift) ? shift : 0) | (flags.contains(.control) ? control : 0)
            | (flags.contains(.alternate) ? option : 0) | (flags.contains(.command) ? command : 0)
    }

    static let modifiers: [UIKeyboardHIDUsage: Int] = [
        .keyboardLeftGUI: 55, .keyboardRightGUI: 54, .keyboardLeftShift: 56, .keyboardRightShift: 60,
        .keyboardLeftAlt: 58, .keyboardRightAlt: 61, .keyboardLeftControl: 59, .keyboardRightControl: 62,
    ]
    /// Keys that type nothing.
    static let special: [UIKeyboardHIDUsage: Int] = [
        .keyboardReturnOrEnter: returns, .keyboardTab: tab, .keyboardDeleteOrBackspace: delete, .keyboardEscape: escape,
        .keyboardLeftArrow: left, .keyboardRightArrow: right, .keyboardDownArrow: down, .keyboardUpArrow: up,
        .keyboardHome: 115, .keyboardPageUp: 116, .keyboardDeleteForward: 117, .keyboardEnd: 119, .keyboardPageDown: 121,
        .keyboardF1: 122, .keyboardF2: 120, .keyboardF3: 99, .keyboardF4: f4, .keyboardF5: 96, .keyboardF6: 97,
        .keyboardF7: 98, .keyboardF8: 100, .keyboardF9: 101, .keyboardF10: 109, .keyboardF11: 103, .keyboardF12: 111,
        .keypadEnter: 76,
    ]
    /// The others by what they type on a US keyboard, without and with Shift.
    private static let plain = Array("asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0 `")
    private static let shifted = Array("ASDFHGZXCV\0BQWERYT!@#$^%+(&_*)}OU{IP\0LJ\"K:|<?NM>\0\0~")

    /// The key for a character, and whether Shift is held.
    static func key(_ character: Character) -> (code: Int, shift: Bool)? {
        guard character != "\0" else { return nil }
        if let code = plain.firstIndex(of: character) { return (code, false) }
        return shifted.firstIndex(of: character).map { ($0, true) }
    }

    /// What the keys from A on type on a US keyboard, in the order of their HID usages.
    private static let places = Array("abcdefghijklmnopqrstuvwxyz1234567890\0\0\0\0 -=[]\\\0;'`,./")

    /// The key of a shortcut. A layout such as Zhuyin has no letters, so there the place
    /// of the key counts.
    static func code(_ key: UIKey) -> Int? {
        if let code = special[key.keyCode] ?? modifiers[key.keyCode] { return code }
        if let typed = key.charactersIgnoringModifiers.lowercased().first, let found = Self.key(typed) { return found.code }
        let place = key.keyCode.rawValue - UIKeyboardHIDUsage.keyboardA.rawValue
        return places.indices.contains(place) ? Self.key(places[place])?.code : nil
    }

    /// Commands that type a text, with keys where a US keyboard has them, since games and
    /// terminals wait for those.
    static func typing(_ text: String) -> [String] {
        var commands: [String] = []
        var other = ""
        func flush() {
            // At most 20 UTF-16 units at once.
            var part = ""
            func send() {
                if !part.isEmpty { commands.append("T " + part.utf8.map { String(format: "%02x", $0) }.joined()) }
                part = ""
            }
            for scalar in other.unicodeScalars {
                if part.utf16.count + String(scalar).utf16.count > 20 { send() }
                part.unicodeScalars.append(scalar)
            }
            send()
            other = ""
        }
        for character in text {
            if character == "\n" || character == "\t" {
                flush()
                commands += press(character == "\n" ? returns : tab)
            } else if let (code, shift) = key(character) {
                flush()
                commands += press(code, shift ? Self.shift : 0)
            } else if !character.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) {
                other.append(character)
            }
        }
        flush()
        return commands
    }
    static func press(_ code: Int, _ flags: Int = 0) -> [String] {
        ["K \(code) 1 0 \(flags)", "K \(code) 0 0 \(flags)"]
    }

    /// The keys that the bar holds for the next one, as the keyboard of that computer calls them.
    static func holding(_ able: Set<Substring>) -> [(name: String, flag: Int)] {
        if able.contains("windows") { return [("Ctrl", control), ("Alt", option), ("Win", command)] }
        if able.contains("linux") { return [("Ctrl", control), ("Alt", option), ("Super", command)] }
        return [("⌃", control), ("⌥", option), ("⌘", command)]
    }

    /// A shortcut with a button of its own.
    struct Shortcut: Identifiable {
        let name: String, code: Int, flags: Int
        var id: String { name }
    }
    /// What closes a window and what quits its app, as people say it on that computer.
    /// On Omarchy, both close the window.
    static func closing(_ able: Set<Substring>) -> [Shortcut] {
        if able.contains("windows") {
            return [Shortcut(name: "Ctrl W", code: w, flags: control), Shortcut(name: "Alt F4", code: f4, flags: option)]
        }
        let held = able.contains("linux") ? "Super " : "⌘"
        return [Shortcut(name: held + "W", code: w, flags: command), Shortcut(name: held + "Q", code: q, flags: command)]
    }
}
