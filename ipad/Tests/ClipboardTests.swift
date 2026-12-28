import XCTest

/// Against the host of host.py. The clipboard has "héllo 注音" at first, see run.
final class ClipboardTests: XCTestCase {
    private var app: XCUIApplication!
    private var given: [String: String] { ProcessInfo.processInfo.environment }
    private var allow: XCUIElement {
        let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
        return springboard.alerts.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Allow' OR label BEGINSWITH '允許'")).firstMatch
    }

    override func setUp() {
        continueAfterFailure = false
        app = XCUIApplication()
        app.launchEnvironment["OMAPORTAL_TEST"] = given["MACHINE"]
        app.launchEnvironment["OMAPORTAL_TEST_KEY"] = given["KEY"]!.replacingOccurrences(of: "|", with: "\n")
        app.launchEnvironment["OMAPORTAL_TEST_OPEN"] = "pattern 1280 720 20"
        app.launch()
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label ENDSWITH ' ms'")).firstMatch.waitForExistence(timeout: 15))
        // Only a hardware keyboard is there from the beginning.
        sleep(1)
        if app.textViews.firstMatch.value(forKey: "hasKeyboardFocus") as? Bool != true { app.buttons["Keyboard"].tap() }
        sleep(1)
        // The first key only takes the keyboard off the screen.
        press(XCUIKeyboardKey.escape.rawValue, [])
        sleep(1)
    }
    /// What the host heard next.
    private func hears(_ expected: String..., file: StaticString = #filePath, line: UInt = #line) {
        let end = Date(timeIntervalSinceNow: 5)
        var said: [String] = []
        while said.count < seen + expected.count, Date() < end {
            usleep(50_000)
            said = ((try? String(contentsOfFile: given["LOG"]!, encoding: .utf8)) ?? "").split(separator: "\n").map(String.init)
        }
        XCTAssertEqual(Array(said.dropFirst(seen)), expected, file: file, line: line)
        seen = said.count
    }
    private var seen = 0
    private func press(_ key: String, _ flags: XCUIElement.KeyModifierFlags = .command) {
        app.typeKey(key, modifierFlags: flags)
        usleep(400_000)
    }

    func testBothWays() {
        hears("C")
        press("v")
        XCTAssertFalse(allow.waitForExistence(timeout: 1), "asked")
        hears("COMMIT Théllo 注音")
        // Now the host is asked first, and what was read is still here.
        press("v", .control)
        hears("O 1", "V 2", "GIVE Théllo 注音")
        // Something newer over there is pasted by itself. This one asks for ours again,
        // which it doesn't get.
        press("c")
        press("v")
        press("v", .control)
        hears("V 8", "V 2", "GIVE nothing")
    }
    func testAsksBeforeAnAppThereGetsIt() {
        hears("C")
        press("v", .control)
        XCTAssertTrue(allow.waitForExistence(timeout: 4), "didn't ask")
        allow.tap()
        hears("O 1", "V 2", "GIVE Théllo 注音")
    }
    func testRefusing() {
        hears("C")
        press("v", .control)
        XCTAssertTrue(allow.waitForExistence(timeout: 4), "didn't ask")
        XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.buttons.matching(NSPredicate(format: "NOT (label BEGINSWITH 'Allow' OR label BEGINSWITH '允許')")).firstMatch.tap()
        hears("O 1", "V 2", "GIVE nothing")
    }
    func testKept() {
        hears("C")
        press("z")
        press("v")
        hears("V 8")
        press("x")
    }
    /// The bar follows what the window is called there.
    func testTitle() {
        XCTAssertTrue(app.staticTexts["pattern 1280 720 20"].exists)
        press("g", .control)
        XCTAssertTrue(app.staticTexts["Holiday 假期.txt"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.staticTexts["pattern 1280 720 20"].exists)
    }
}
