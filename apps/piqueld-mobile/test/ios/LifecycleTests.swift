import XCTest

final class LifecycleTests: PiqueldUITest {
    private var output: XCUIElement {
        app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'served request'")).firstMatch
    }

    private func returnFromBackground() throws {
        XCUIDevice.shared.press(.home)
        XCTAssertTrue(app.wait(for: .runningBackground, timeout: 5)
            || app.state == .runningBackgroundSuspended)
        try control("idle")
        app.activate()
        XCTAssertTrue(app.wait(for: .runningForeground, timeout: 10))
    }

    private func openService(_ name: String) {
        tap("Apps")
        tap("\(name)-shared")
        tap("production")
        XCTAssertTrue(element("\(name)-shared / production").waitForExistence(timeout: 10))
    }

    private func checkSharedLink() throws {
        tap("Revision 1")
        tap("Deployment actions")
        tap("Share link")
        tap("Copy")
        tap("Home")
        tap("Profiles")
        tap("Add profile")
        let field = app.textFields["Dashboard address"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        field.press(forDuration: 1)
        tap("Paste")
        XCTAssertEqual(field.value as? String, try fixtureValue("link"))
        tap("Close")
    }

    private func checkRefresh() throws {
        XCTAssertTrue(element("Daemon").waitForExistence(timeout: 10))
        try control("disconnect")
        let page = app.scrollViews.firstMatch
        let start = page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.25))
        let end = page.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.85))
        start.press(forDuration: 0.1, thenDragTo: end)
        let stale = element("Couldn’t refresh")
        XCTAssertTrue(stale.waitForExistence(timeout: 10))
        XCTAssertTrue(stale.label.contains("Showing data from"))
        XCTAssertTrue(element("Daemon").exists)
        try control("connect")
        try returnFromBackground()
        XCTAssertTrue(stale.waitForNonExistence(timeout: 10))
    }

    private func checkTerminal() throws {
        tap("Terminal")
        tap("web")
        let connected = app.staticTexts.matching(NSPredicate(format: "label ENDSWITH 'Connected'")).firstMatch
        XCTAssertTrue(connected.waitForExistence(timeout: 10))
        tap("Terminal options")
        tap("Larger text")
        tap("Terminal options")
        tap("Find in terminal")
        let field = NSPredicate(
            format: "identifier == %@ OR placeholderValue == %@", "terminal-search", "Find in terminal"
        )
        let search = app.descendants(matching: .any).matching(field).firstMatch
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        search.typeText("resized to")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label MATCHES '[0-9]+/[0-9]+'"))
            .firstMatch.waitForExistence(timeout: 5))
        tap("Done finding")
        tap("Terminal options")
        tap("New terminal")
        app.alerts.buttons["Run"].tap()
        try control("terminals")
        try returnFromBackground()
        try control("finished")
        XCTAssertTrue(element("Run in web").waitForExistence(timeout: 10))
        XCTAssertFalse(element("Terminal options").exists)
        XCTAssertFalse(connected.exists)
    }

    func testTwoProfilesAcrossInterruptions() throws {
        continueAfterFailure = false
        app.launch()
        try beginSignIn("alpha")
        tap("Cancel")
        XCTAssertTrue(element("Sign in").waitForExistence(timeout: 10))
        tap("Close")
        XCTAssertTrue(element("Welcome to piqueld").waitForExistence(timeout: 5))

        let alpha = try fixtureValue("alpha").replacingOccurrences(of: "https://", with: "")
        let beta = try fixtureValue("beta").replacingOccurrences(of: "https://", with: "")
        try signIn()
        tap("Profiles")
        try signIn("beta")
        XCTAssertTrue(app.navigationBars[beta].waitForExistence(timeout: 30))
        app.terminate()
        app.launch()
        tap("Apps")
        XCTAssertTrue(element("beta-shared").waitForExistence(timeout: 15))
        XCTAssertFalse(element("alpha-shared").exists)
        XCTAssertFalse(element("beta-private").exists)

        tap("Home")
        tap("Profiles")
        tap(alpha)
        openService("alpha")
        try checkSharedLink()
        try checkRefresh()

        tap("Apps")
        tap("Deployment actions")
        tap("Open environment")
        try checkLiveLogs()
        try checkTerminal()

        tap("Home")
        tap("Profiles")
        tap(beta)
        openService("beta")
        try checkRestrictedProfile()
        tap("Home")
        tap("Profiles")
        tap("Sign out")
        app.alerts.buttons["Sign out"].tap()
        tap("Remove profile")
        app.alerts.buttons["Remove profile"].tap()
        XCTAssertTrue(element("\(alpha), ada").waitForExistence(timeout: 10))
        XCTAssertFalse(element(beta).exists)
        app.terminate()
        app.launch()
        tap("Apps")
        XCTAssertTrue(element("alpha-private").waitForExistence(timeout: 15))
        XCTAssertFalse(element("beta-shared").exists)
    }

    private func checkLiveLogs() throws {
        tap("Logs")
        XCTAssertTrue(output.waitForExistence(timeout: 15))
        tap("Pause")
        try control("idle")
        tap("Follow live")
        try control("following")
        try returnFromBackground()
        try control("following")
        try control("disconnect")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'Reconnecting'"))
            .firstMatch.waitForExistence(timeout: 10))
        XCTAssertTrue(output.exists)
        try control("connect")
        try control("following")
        app.navigationBars.buttons.firstMatch.tap()
        try control("idle")
    }

    private func checkRestrictedProfile() throws {
        XCTAssertFalse(element("Terminal options").exists)
        tap("Terminal")
        XCTAssertTrue(element("Command access required").waitForExistence(timeout: 10))
        app.navigationBars.buttons.firstMatch.tap()
        tap("Logs")
        XCTAssertTrue(output.waitForExistence(timeout: 15))
        try control("withdraw")
        try control("idle")
        XCTAssertTrue(element("Access to this output ended").waitForExistence(timeout: 10)
            || element("No longer available").exists)
        XCTAssertFalse(output.exists)
    }
}
