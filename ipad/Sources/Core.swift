import Foundation

struct Problem: LocalizedError {
    let text: String
    var errorDescription: String? { text }
    /// The fingerprint, if the user has to look at it first.
    var unknown: String? { rest("UNKNOWN_HOST ") }
    var changed: String? { rest("CHANGED_HOST ") }
    var refused: Bool { text == "KEY_REFUSED" }
    private func rest(_ start: String) -> String? {
        text.hasPrefix(start) ? String(text.dropFirst(start.count)) : nil
    }
}

/// The Rust half.
enum Core {
    static func text(_ raw: UnsafeMutablePointer<CChar>?) -> String? {
        guard let raw else { return nil }
        defer { omaportal_free(raw) }
        return String(cString: raw)
    }

    private final class Answer { var result: Result<Data, Error> = .failure(Problem(text: "No answer")) }

    static func ask(_ machine: String, _ request: String) async throws -> Data {
        try await withCheckedThrowingContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async {
                let answer = Answer()
                omaportal_ask(machine, request, Unmanaged.passUnretained(answer).toOpaque()) { context, ok, bytes, length in
                    let answer = Unmanaged<Answer>.fromOpaque(context!).takeUnretainedValue()
                    let data = length > 0 ? Data(bytes: bytes!, count: length) : Data()
                    answer.result = ok ? .success(data) : .failure(Problem(text: String(decoding: data, as: UTF8.self)))
                }
                done.resume(with: answer.result)
            }
        }
    }
}

/// What a computer has open and could open.
struct Catalog: Decodable {
    struct App: Decodable { var name: String; var icon: String?; var running: Bool?; var system: Bool? }
    struct Window: Decodable, Identifiable { var id: Int; var pid: Int; var bundle: String; var title: String }
    var host: String?
    var apps: [String: App]
    var windows: [Window]

    /// Whether the host knows this word. Older ones know fewer.
    func has(_ ability: String) -> Bool { host?.split(separator: " ").contains(Substring(ability)) == true }
    /// A Mac quits what runs, even without a window. The others close windows.
    func canQuit(_ app: String) -> Bool {
        has("quit") && app != "com.apple.finder"
            && (windows.contains { $0.bundle == app } || !has("linux") && apps[app]?.running == true)
    }
}

/// One stream. It calls back on a thread of its own, except for `ended`.
final class Session {
    var connected: (_ size: CGSize, _ allowed: Bool, _ way: String) -> Void = { _, _, _ in }
    var format: (Data) -> Void = { _ in }
    var frame: (_ data: Data, _ geometry: UInt64) -> Void = { _, _ in }
    var audio: (Data) -> Void = { _ in }
    var cursor: (Data) -> Void = { _ in }
    var able: (_ words: Set<Substring>) -> Void = { _ in }
    /// These have the number of a change of the clipboard there, except for `wanted`,
    /// which has that of the one here.
    var copied: (_ packet: Data, _ change: UInt32) -> Void = { _, _ in }
    var kept: (_ why: UInt8, _ change: UInt32) -> Void = { _, _ in }
    var wanted: (_ change: UInt32) -> Void = { _ in }
    var refused: () -> Void = {}
    var titled: (_ title: String) -> Void = { _ in }
    var pulse: (_ microseconds: UInt64) -> Void = { _ in }
    var ended: (_ why: String) -> Void = { _ in }

    private var raw: OpaquePointer?

    func open(_ machine: String, _ request: String) {
        // Until ENDED.
        let context = Unmanaged.passRetained(self).toOpaque()
        raw = omaportal_open(machine, request, context) { context, kind, id, geometry, time, bytes, length in
            let unmanaged = Unmanaged<Session>.fromOpaque(context!)
            let session = unmanaged.takeUnretainedValue()
            let data = length > 0 ? Data(bytes: bytes!, count: length) : Data()
            session.hear(Int(kind), id, geometry, time, data)
            if Int(kind) == OMAPORTAL_ENDED { unmanaged.release() }
        }
        if raw == nil { Unmanaged<Session>.fromOpaque(context).release() }
    }

    private func hear(_ kind: Int, _ id: UInt64, _ geometry: UInt64, _ time: UInt64, _ data: Data) {
        switch kind {
        case OMAPORTAL_CONNECTED:
            let words = String(decoding: data, as: UTF8.self).split(separator: " ")
            guard words.count == 4, let width = Double(words[0]), let height = Double(words[1]) else { return }
            connected(CGSize(width: width, height: height), words[2] == "1", String(words[3]))
        case OMAPORTAL_FORMAT: format(data)
        case OMAPORTAL_FRAME:
            let start = DispatchTime.now().uptimeNanoseconds
            frame(data, geometry)
            let spent = (DispatchTime.now().uptimeNanoseconds - start) / 1000
            // The other thread may still be about to store it.
            DispatchQueue.main.async { if let raw = self.raw { omaportal_ack(raw, id, spent) } }
        case OMAPORTAL_AUDIO: audio(data)
        case OMAPORTAL_CURSOR: cursor(data)
        case OMAPORTAL_PULSE: pulse(time)
        case OMAPORTAL_ABLE: able(Set(String(decoding: data, as: UTF8.self).split(separator: " ")))
        case OMAPORTAL_CLIP: copied(data, UInt32(truncatingIfNeeded: time))
        case OMAPORTAL_KEPT: if let why = data.first { kept(why, UInt32(truncatingIfNeeded: time)) }
        case OMAPORTAL_WANTED: wanted(UInt32(truncatingIfNeeded: time))
        case OMAPORTAL_REFUSED: refused()
        case OMAPORTAL_TITLE: titled(String(decoding: data, as: UTF8.self))
        case OMAPORTAL_ENDED:
            let why = String(decoding: data, as: UTF8.self)
            DispatchQueue.main.async { self.ended(why) }
        default: break
        }
    }

    /// On the main thread, like `close`.
    func send(_ command: String, at geometry: UInt64) {
        guard let raw else { return }
        if !omaportal_send(raw, geometry, command) { NSLog("Refused: %@", command) }
    }
    /// See Clipboard for what is in a packet.
    func paste(_ packet: Data, at geometry: UInt64) {
        guard let raw else { return }
        packet.withUnsafeBytes { bytes in
            _ = omaportal_paste(raw, geometry, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
        }
    }
    func give(_ change: UInt32, _ packet: Data?) {
        guard let raw else { return }
        (packet ?? Data()).withUnsafeBytes { bytes in
            omaportal_give(raw, change, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
        }
    }
    func close() {
        guard let raw else { return }
        self.raw = nil
        omaportal_close(raw)
    }
    deinit { if let raw { omaportal_close(raw) } }
}
