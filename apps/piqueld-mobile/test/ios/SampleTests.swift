import XCTest

final class SampleTests: PiqueldUITest {
    func testFailedDeployment() throws {
        captureSampleFailure()
        addUIInterruptionMonitor(withDescription: "Unexpected consent request") { _ in
            XCTFail("The sample opened a system prompt")
            return false
        }

        let revision = try XCTUnwrap(ProcessInfo.processInfo.environment["PIQUELD_REVISION"])
        app.launchEnvironment["PIQUELD_SAMPLE"] = "1"
        app.launch()
        XCTAssertTrue(element("Welcome to piqueld").waitForExistence(timeout: 15))
        XCTAssertTrue(app.staticTexts["Build \(revision)"].exists)
        tap("Sample installation")
        XCTAssertTrue(element("Needs attention").waitForExistence(timeout: 10))
        tap("search / production")

        let failure = element("Wait for healthy replicas, Failed")
        XCTAssertTrue(element("What went wrong").waitForExistence(timeout: 10))
        XCTAssertTrue(app.descendants(matching: .any).matching(
            NSPredicate(format: "label BEGINSWITH 'Failed' AND label CONTAINS 'Revision 5,'")
        ).firstMatch.exists)
        XCTAssertTrue(failure.waitForExistence(timeout: 5))
        XCTAssertTrue(failure.label.hasSuffix(", indexer"))

        assertNoPrompt()
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 5)
            || app.state == .runningBackgroundSuspended)
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
        XCTAssertTrue(failure.waitForExistence(timeout: 5))
        assertNoPrompt()
    }

    private func assertNoPrompt() {
        XCTAssertFalse(XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.firstMatch.exists)
        XCTAssertFalse(app.alerts.firstMatch.exists)
    }
}
