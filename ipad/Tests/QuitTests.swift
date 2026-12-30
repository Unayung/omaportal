import XCTest

/// Against a made-up host, see ipad/Tests/run.
final class QuitTests: XCTestCase {
    private func launch(_ machine: String? = nil) -> XCUIApplication {
        let app = XCUIApplication(), given = ProcessInfo.processInfo.environment
        app.launchEnvironment["OMAPORTAL_TEST"] = machine ?? given["MACHINE"]
        app.launchEnvironment["OMAPORTAL_TEST_KEY"] = given["KEY"]!.replacingOccurrences(of: "|", with: "\n")
        app.launch()
        return app
    }
    private var asked: String { (try? String(contentsOfFile: ProcessInfo.processInfo.environment["LOG"]!, encoding: .utf8)) ?? "" }

    func testAsksTwice() throws {
        let app = launch()
        XCTAssertTrue(app.staticTexts["My game"].waitForExistence(timeout: 15))
        let quit = app.buttons.matching(identifier: "Quit")
        // Two windows of the game, the game and the notes with a window. Not the closed app.
        XCTAssertEqual(quit.count, 5)
        quit.element(boundBy: 0).doubleTap()
        XCTAssertTrue(app.staticTexts["This closes all 2 windows of Game."].waitForExistence(timeout: 3))
        XCTAssertEqual(asked, "")
        // Another row asks for itself. It is the first one now that still says Quit.
        quit.element(boundBy: 0).tap()
        XCTAssertEqual(app.buttons.matching(identifier: "Really quit").count, 1)
        XCTAssertEqual(asked, "")
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.lifetime = .keepAlways
        add(shot)
        app.buttons["Really quit"].tap()
        XCTAssertTrue(app.staticTexts["My game"].waitForNonExistence(timeout: 8))
        XCTAssertEqual(asked, "quit game\n")
        XCTAssertTrue(app.staticTexts["My notes"].exists)
    }

    /// It tells how to see the fingerprint there, which is different on Windows.
    func testFingerprint() throws {
        var machine = try JSONSerialization.jsonObject(with: Data(ProcessInfo.processInfo.environment["MACHINE"]!.utf8)) as! [String: Any]
        let print = machine.removeValue(forKey: "known") as! String
        for (windows, command) in [(false, "ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub"), (true, "ssh-keyscan -t ed25519 localhost | ssh-keygen -lf -")] {
            machine["windows"] = windows
            let app = launch(String(decoding: try JSONSerialization.data(withJSONObject: machine), as: UTF8.self))
            XCTAssertTrue(app.staticTexts["Is this your computer?"].waitForExistence(timeout: 15))
            XCTAssertTrue(app.staticTexts[print].exists)
            XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "On that computer, \(command) shows it")).firstMatch.exists, command)
        }
    }

    func testOlderHost() throws {
        let app = launch()
        XCTAssertTrue(app.staticTexts["My game"].waitForExistence(timeout: 15))
        XCTAssertEqual(app.buttons.matching(identifier: "Quit").count, 0)
    }
}
