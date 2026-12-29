import GameController
import XCTest

/// The keys of a made-up controller.
final class PadTests: XCTestCase {
    private let pad = GCController.withExtendedGamepad().extendedGamepad!

    func testButtons() {
        XCTAssertEqual(Pad.keys(pad), [])
        // By place: the one at the bottom is a Switch's B, and the one at the right its A.
        pad.buttonA.setValue(1)
        XCTAssertEqual(Pad.keys(pad), [40])
        pad.buttonA.setValue(0)
        pad.buttonB.setValue(1)
        pad.leftTrigger.setValue(1)
        pad.buttonMenu.setValue(1)
        XCTAssertEqual(Pad.keys(pad), [38, 6, 36])
    }
    func testStick() {
        let ways: [(Float, Float, Set<Int>)] = [
            (0, 1, [13]), (1, 1, [13, 2]), (1, 0, [2]), (1, -1, [2, 1]), (0, -1, [1]), (-1, -1, [1, 0]), (-1, 0, [0]), (-1, -0.01, [0]), (-1, 1, [0, 13]),
            (0.2, 0.2, []),
        ]
        for (x, y, keys) in ways {
            pad.leftThumbstick.setValueForXAxis(x, yAxis: y)
            XCTAssertEqual(Pad.keys(pad), keys, "\(x) \(y)")
        }
        // It lets go later than it starts.
        pad.leftThumbstick.setValueForXAxis(0.35, yAxis: 0)
        XCTAssertEqual(Pad.keys(pad), [])
        XCTAssertEqual(Pad.keys(pad, [2]), [2])
    }
}
