import Foundation
import Observation
import Security

struct Machine: Codable, Identifiable, Hashable {
    var id = UUID()
    var name = ""
    var host = ""
    var port = 22
    var user = ""
    /// The fingerprint that the user has agreed to.
    var known: String?
    var windows = false
}

/// The computers, and the key that lets this iPad in.
@Observable
final class Store {
    var machines: [Machine] { didSet { save() } }
    /// Goes up whenever the app comes back.
    private(set) var returns = 0
    let key: String

    init() {
        let saved = UserDefaults.standard.data(forKey: "machines")
        machines = saved.flatMap { try? JSONDecoder().decode([Machine].self, from: $0) } ?? []
        key = Keychain.key()
        #if DEBUG
        if let test = ProcessInfo.processInfo.environment["OMAPORTAL_TEST"],
           let machine = try? JSONDecoder().decode(TestMachine.self, from: Data(test.utf8)) {
            UserDefaults.standard.removeObject(forKey: "full")
            machines = [Machine(name: "Test", host: machine.host, port: machine.port, user: machine.user, known: machine.known, windows: machine.windows ?? false)]
        }
        #endif
    }

    var publicKey: String { Core.text(omaportal_public_key(key)) ?? "" }

    func returned() {
        omaportal_forget()
        returns += 1
    }

    private func save() {
        UserDefaults.standard.set(try? JSONEncoder().encode(machines), forKey: "machines")
    }

    /// The same for the Rust half.
    func json(_ machine: Machine) -> String {
        var fields: [String: Any] = [
            "host": machine.host, "port": machine.port, "user": machine.user,
            "key": key, "windows": machine.windows,
        ]
        fields["known"] = machine.known
        return String(decoding: try! JSONSerialization.data(withJSONObject: fields), as: UTF8.self)
    }
}

#if DEBUG
private struct TestMachine: Decodable { var host: String, port: Int, user: String, known: String?, windows: Bool? }
#endif

private enum Keychain {
    private static let place: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword, kSecAttrService: "ssh-key", kSecAttrAccount: "omaportal",
    ]
    /// Made once. It never leaves this iPad.
    static func key() -> String {
        #if DEBUG
        if let key = ProcessInfo.processInfo.environment["OMAPORTAL_TEST_KEY"] { return key }
        #endif
        var found: CFTypeRef?
        let query = place.merging([kSecReturnData: true]) { $1 }
        if SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data {
            return String(decoding: data, as: UTF8.self)
        }
        let key = Core.text(omaportal_new_key()) ?? ""
        let item = place.merging([
            kSecValueData: Data(key.utf8),
            kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        ]) { $1 }
        SecItemAdd(item as CFDictionary, nil)
        return key
    }
}
