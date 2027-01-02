import XCTest

@MainActor
final class LockTests: PiqueldUITest {
    private func toggleLock() {
        let control = app.switches["App lock"]
        XCTAssertTrue(control.waitForExistence(timeout: 10))
        control.tap()
    }

    private func leaveApp() {
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 5)
            || app.state == .runningBackgroundSuspended)
    }

    private func expectLock() {
        XCTAssertTrue(element("piqueld is locked").waitForExistence(timeout: 10))
        XCTAssertFalse(element("App lock").exists)
        XCTAssertFalse(element("Needs attention").exists)
    }

    func testAppLock() throws {
        captureSampleFailure()
        app.launchEnvironment["PIQUELD_TEST_ENROLLMENT"] = "first"
        app.launchEnvironment["PIQUELD_TEST_CANCEL"] = "1"
        app.launch()
        toggleLock()
        tap("Lock after")
        tap("1 minute")
        leaveApp()
        app.activate()
        tap("Lock after")
        tap("Immediately")

        leaveApp()
        app.activate()
        expectLock()
        app.open(try XCTUnwrap(URL(string: "piqueld-mobile:///profiles/sample")))
        expectLock()
        tap("Unlock")
        expectLock()
        tap("Use passcode")
        XCTAssertTrue(element("Needs attention").waitForExistence(timeout: 10))

        app.terminate()
        app.launchEnvironment["PIQUELD_TEST_ENROLLMENT"] = "changed"
        app.launchEnvironment.removeValue(forKey: "PIQUELD_TEST_CANCEL")
        app.launch()
        expectLock()
        XCTAssertFalse(element("Unlock").exists)
        tap("Use passcode")
        XCTAssertTrue(element("App lock").waitForExistence(timeout: 10))

        app.terminate()
        app.launch()
        expectLock()
        tap("Unlock")
        toggleLock()
        let removed = expectation(for: NSPredicate(format: "exists == false"),
                                  evaluatedWith: element("Lock after"))
        wait(for: [removed], timeout: 5)
        leaveApp()
        app.activate()
        XCTAssertTrue(element("App lock").waitForExistence(timeout: 10))
    }
}
