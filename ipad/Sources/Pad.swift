import GameController
import UIKit

/// A game controller that is paired with this device, for a game over there. A Mac lets nobody
/// pretend to be a controller, so the game gets keys that stand for its buttons: W, A, S and D
/// for the left stick, and J, K, U and I for A, B, X and Y, by their places on a Switch.
final class Pad {
    static let a = 38, b = 40, x = 32, y = 34

    /// A key and whether it is down.
    var send: (Int, Bool) -> Void = { _, _ in }
    var on = false { didSet { if on != oldValue { read() } } }
    private var down: Set<Int> = []
    private var watching: [NSObjectProtocol] = []

    init() {
        let center = NotificationCenter.default
        for name in [Notification.Name.GCControllerDidConnect, .GCControllerDidDisconnect] {
            watching.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in self?.listen() })
        }
        // Nothing is heard of a button that is let go of in another app.
        watching.append(center.addObserver(forName: UIApplication.willResignActiveNotification, object: nil, queue: .main) { [weak self] _ in self?.press([]) })
        listen()
    }
    deinit { watching.forEach(NotificationCenter.default.removeObserver) }

    static var here: Bool { GCController.controllers().contains { $0.extendedGamepad != nil } }

    private func listen() {
        for pad in GCController.controllers() {
            pad.extendedGamepad?.valueChangedHandler = { [weak self] _, _ in self?.read() }
        }
        read()
    }
    private func read() {
        guard on else { return press([]) }
        let pads = GCController.controllers().compactMap(\.extendedGamepad)
        press(pads.reduce(into: []) { $0.formUnion(Self.keys($1, down)) })
    }
    private func press(_ keys: Set<Int>) {
        let (gone, new) = (down.subtracting(keys), keys.subtracting(down))
        down = keys
        gone.sorted().forEach { send($0, false) }
        new.sorted().forEach { send($0, true) }
    }

    /// The keys for what is pressed. `down` are those of a moment ago.
    static func keys(_ pad: GCExtendedGamepad, _ down: Set<Int> = []) -> Set<Int> {
        var keys: Set<Int> = []
        for (button, key) in zip([pad.buttonA, pad.buttonB, pad.buttonX, pad.buttonY], faces(pad)) where button.isPressed { keys.insert(key) }
        let others: [(GCControllerButtonInput?, Int)] = [
            (pad.leftShoulder, 12), (pad.rightShoulder, 14), (pad.leftTrigger, 6), (pad.rightTrigger, 8),
            (pad.leftThumbstickButton, 3), (pad.rightThumbstickButton, 5), (pad.buttonMenu, Keys.returns), (pad.buttonOptions, Keys.tab),
            (pad.dpad.left, Keys.left), (pad.dpad.right, Keys.right), (pad.dpad.down, Keys.down), (pad.dpad.up, Keys.up),
        ]
        for (button, key) in others where button?.isPressed == true { keys.insert(key) }
        return keys.union(way(pad.leftThumbstick.xAxis.value, pad.leftThumbstick.yAxis.value, down))
    }
    /// W, A, S and D for one of eight directions. A stick near the edge of the middle doesn't flutter.
    private static func way(_ x: Float, _ y: Float, _ down: Set<Int>) -> Set<Int> {
        let (w, a, s, d) = (13, 0, 1, 2)
        guard hypot(x, y) > (down.isDisjoint(with: [w, a, s, d]) ? 0.4 : 0.3) else { return [] }
        let eighth = Int((atan2(y, x) / (.pi / 4)).rounded())
        return [[a], [a, s], [s], [s, d], [d], [d, w], [w], [w, a], [a]][eighth + 4]
    }
    /// The keys of buttonA, B, X and Y. The system names these by their place, with A at the bottom,
    /// where a Nintendo controller has its B. So its own letters count, if it has any.
    private static func faces(_ pad: GCExtendedGamepad) -> [Int] {
        let place = [b, a, y, x]
        let called = [pad.controller?.productCategory, pad.controller?.vendorName].compactMap { $0?.lowercased() }.joined()
        guard ["switch", "nintendo", "joy-con"].contains(where: called.contains) else { return place }
        let letters = ["A": a, "B": b, "X": x, "Y": y]
        let named = [pad.buttonA, pad.buttonB, pad.buttonX, pad.buttonY].compactMap { button in
            button.localizedName?.split(separator: " ").compactMap { letters[String($0)] }.first
        }
        return Set(named).count == 4 ? named : place
    }
}
