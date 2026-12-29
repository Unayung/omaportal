import UIKit
import UniformTypeIdentifiers

/// The clipboard of this iPad, as one with those of the other computers: what was copied
/// last counts. iPadOS asks the user before an app reads what another one has copied, so
/// that only happens when something is pasted.
final class Clipboard {
    static let shared = Clipboard()
    static let text = 1, image = 2
    /// The most that fits through, and how long a password stays.
    private static let most = 64 << 20, brief = 60.0

    /// Up to this change, that computer has something newer than the iPad, or the same.
    private var there: (change: Int, computer: UUID)?
    /// What was read last.
    private var kept: (change: Int, packet: Data)?
    private let queue = DispatchQueue(label: "clipboard", qos: .userInitiated)
    private var board: UIPasteboard { .general }

    /// Its number, as the protocol wants it.
    var change: UInt32 { UInt32(truncatingIfNeeded: board.changeCount) }

    /// What a computer could paste from here, unless it has something newer.
    func offers(_ computer: UUID) -> Int? {
        if let there, there.computer == computer, there.change == board.changeCount { return nil }
        return board.hasStrings || board.hasURLs ? Self.text : board.hasImages ? Self.image : nil
    }

    /// What is in it now, or nothing if the user doesn't allow that. The answer comes on the
    /// main thread. If the user has just asked to paste, iPadOS knows that only until this
    /// returns. Otherwise it may ask, and everything else goes on meanwhile.
    func read(pasting: Bool, _ done: @escaping (Data?) -> Void) {
        let change = board.changeCount
        if let kept, kept.change == change { return done(kept.packet) }
        let finish = { (pack: () -> Data?) in
            let packet = pack().flatMap { (2...Self.most).contains($0.count) ? $0 : nil }
            DispatchQueue.main.async {
                if let packet { self.kept = (change, packet) }
                done(packet)
            }
        }
        if pasting {
            let pack = content()
            queue.async { finish(pack) }
        } else {
            queue.async { finish(self.content()) }
        }
    }
    /// Pictures take a moment to become a PNG, which is left for later.
    private func content() -> () -> Data? {
        if board.hasStrings || board.hasURLs {
            let text = board.string ?? board.url?.absoluteString
            return { text.map { Data("T".utf8) + Data($0.utf8) } }
        }
        if let png = board.data(forPasteboardType: UTType.png.identifier) {
            return { Data("I".utf8) + png }
        }
        let image = board.image
        return { image.flatMap(Self.upright)?.pngData().map { Data("I".utf8) + $0 } }
    }
    /// A PNG can't say that a photo has to be turned.
    private static func upright(_ image: UIImage) -> UIImage? {
        guard image.imageOrientation != .up else { return image }
        let format = UIGraphicsImageRendererFormat()
        format.scale = image.scale
        return UIGraphicsImageRenderer(size: image.size, format: format).image { _ in image.draw(at: .zero) }
    }

    /// Somebody copied this there.
    func take(_ packet: Data, from computer: UUID) {
        let content = Data(packet.dropFirst())
        switch packet.first {
        case UInt8(ascii: "T"): board.string = String(decoding: content, as: UTF8.self)
        case UInt8(ascii: "P"):
            let item = [UTType.utf8PlainText.identifier: String(decoding: content, as: UTF8.self)]
            board.setItems([item], options: [.localOnly: true, .expirationDate: Date(timeIntervalSinceNow: Self.brief)])
        case UInt8(ascii: "I"): board.setData(content, forPasteboardType: UTType.png.identifier)
        // Files stay there, and can be pasted there.
        default: break
        }
        there = (board.changeCount, computer)
    }
    /// That computer has something newer that isn't coming.
    func passed(_ computer: UUID) { there = (board.changeCount, computer) }
    /// It has nothing anymore, not even what came from there.
    func emptied(_ computer: UUID) { if there?.computer == computer { there = nil } }
}
