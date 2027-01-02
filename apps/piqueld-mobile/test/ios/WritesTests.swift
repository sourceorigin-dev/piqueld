import XCTest

final class WritesTests: PiqueldUITest {
    func testSaveDeployAndKeepConflictingDraft() throws {
        continueAfterFailure = false
        app.launch()
        try signIn()
        try connectGitHubApp()
        XCTAssertEqual(try control("writes/state"), "replicas=1 deployments=1")
        tap("Apps")
        tap("alpha-shared")
        tap("Manifest")
        tap("web")
        let copies = app.textFields["Copies to run"]
        XCTAssertTrue(copies.waitForExistence(timeout: 10))
        copies.tap()
        copies.typeText(XCUIKeyboardKey.delete.rawValue + "2")
        tap("Save replicas")
        let save = app.alerts.buttons["Save"]
        XCTAssertTrue(save.waitForExistence(timeout: 5))
        save.tap()
        XCTAssertTrue(element("Save replicas").waitForNonExistence(timeout: 10))
        XCTAssertEqual(try control("writes/state"), "replicas=2 deployments=1")

        app.navigationBars.buttons.firstMatch.tap()
        app.navigationBars.buttons.firstMatch.tap()
        tap("production")
        tap("Environment actions")
        tap("Deploy")
        let alert = app.alerts.firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        let message = alert.staticTexts.allElementsBoundByIndex.map(\.label).joined()
        XCTAssertTrue(message.contains("jobs and migrations"))
        XCTAssertTrue(message.contains("Volumes keep their data"))
        alert.buttons["Deploy"].doubleTap()
        let deployed = NSPredicate(
            format: "label BEGINSWITH %@ OR label BEGINSWITH %@",
            "Succeeded, Revision 2\n", "Succeeded, Revision 2,"
        )
        XCTAssertTrue(app.descendants(matching: .any).matching(deployed).firstMatch.waitForExistence(timeout: 30))
        XCTAssertEqual(try control("writes/state"), "replicas=2 deployments=2")

        app.navigationBars.buttons.firstMatch.tap()
        app.navigationBars.buttons.firstMatch.tap()
        tap("Manifest")
        tap("web")
        XCTAssertTrue(copies.waitForExistence(timeout: 10))
        copies.tap()
        copies.typeText(XCUIKeyboardKey.delete.rawValue + "4")
        try control("writes/concurrent")
        tap("Save replicas")
        tap("Save")
        XCTAssertTrue(app.alerts["Couldn’t confirm the change"].waitForExistence(timeout: 10))
        app.alerts.buttons["OK"].tap()
        XCTAssertTrue(element("The manifest changed").waitForExistence(timeout: 10))
        XCTAssertEqual(copies.value as? String, "4")
        XCTAssertEqual(try control("writes/state"), "replicas=3 deployments=2")
    }

    private func connectGitHubApp() throws {
        try control("writes/github")
        tap("Server")
        tap("GitHub App")
        tap("Connect on the dashboard")
        tap("Create test app")
        XCTAssertTrue(element("Test app connected").waitForExistence(timeout: 10))
        tap("Done")
        let connected = NSPredicate(format: "label BEGINSWITH 'Mobile test' AND label CONTAINS 'Connected to example'")
        XCTAssertTrue(app.descendants(matching: .any).matching(connected).firstMatch.waitForExistence(timeout: 10))
    }
}
