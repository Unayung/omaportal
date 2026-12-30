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
        app.launchEnvironment["OMAPORTAL_TEST"] = name.contains("OnWindows") ? given["MACHINE"]!.replacingOccurrences(of: "}", with: #","windows":true}"#) : given["MACHINE"]
        app.launchEnvironment["OMAPORTAL_TEST_KEY"] = given["KEY"]!.replacingOccurrences(of: "|", with: "\n")
        app.launchEnvironment["OMAPORTAL_TEST_OPEN"] = "pattern 1280 720 20"
        if name.contains("testController") { app.launchEnvironment["OMAPORTAL_TEST_PAD"] = "1" }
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
    /// The ⌘ or Super of the bar, for the keys that iPadOS doesn't give up.
    private func hold(_ key: String) {
        app.buttons[name.contains("OfAMac") ? "⌘" : "Super"].tap()
        press(key, [])
    }
    /// iPadOS would like to have these.
    func testShortcuts() {
        for key in ["e", "f", "g", ".", "r", "n"] { press(key) }
        press(".", [.command, .shift])
        press("g", [.command, .shift])
        press("f", [.command, .option])
        hold("m")
        hears("C", "K 14 8", "K 3 8", "K 5 8", "K 47 8", "K 15 8", "K 45 8", "K 47 9", "K 5 9", "K 3 12", "K 46 8")
    }
    /// The first would hide the only window that is here, and the last leaves the app open.
    func testShortcutsOfAMac() {
        hold("m")
        press("f")
        hears("C", "K 3 8")
        hold("q")
        XCTAssertTrue(app.buttons["Keyboard"].waitForNonExistence(timeout: 3))
        hears()
    }
    /// The buttons that close things are called what they are there. They always get there,
    /// even the one that only leaves if a keyboard sends it.
    private func close(_ window: String, _ app: String) {
        for name in [window, app] {
            self.app.buttons[name].tap()
            usleep(400_000)
        }
    }
    func testClosingOnAMac() {
        close("⌘W", "⌘Q")
        hears("C", "K 13 8", "K 12 8")
        XCTAssertTrue(app.buttons["Keyboard"].exists)
    }
    func testClosingOnOmarchy() {
        close("Super W", "Super Q")
        hears("C", "K 13 8", "K 12 8")
    }
    func testClosingOnWindows() {
        // What the bar holds isn't for these.
        app.buttons["Win"].tap()
        close("Ctrl W", "Alt F4")
        hears("C", "K 13 2", "K 118 4")
    }
    /// The one here presses A every 3 seconds. It only plays once it is told to.
    func testController() {
        sleep(4)
        hears("C")
        app.buttons["Controller on"].tap()
        hears("P 40 1", "P 40 0")
        XCTAssertFalse(app.keyboards.firstMatch.exists)
        app.buttons["Keyboard"].tap()
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 3))
        app.buttons["Controller off"].tap()
        sleep(4)
        hears()
    }
    /// The bar goes away, comes for a moment, and stays again, all with the same connection.
    func testFull() {
        let keyboard = app.buttons["Keyboard"], handle = app.buttons["Show the bar"]
        let look = { [self] in
            let shot = XCTAttachment(screenshot: app.screenshot())
            shot.lifetime = .keepAlways
            add(shot)
        }
        app.buttons["Hide the bar"].tap()
        XCTAssertTrue(handle.waitForExistence(timeout: 2))
        XCTAssertFalse(keyboard.exists)
        look()
        handle.tap()
        XCTAssertTrue(keyboard.waitForExistence(timeout: 2))
        look()
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 6))
        // It waits for the key.
        handle.tap()
        app.buttons["⌘"].tap()
        sleep(5)
        XCTAssertTrue(keyboard.exists)
        press("r", [])
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 6))
        handle.tap()
        app.buttons["Keep the bar"].tap()
        sleep(5)
        XCTAssertTrue(keyboard.exists)
        hears("C", "K 15 8")
    }
}
