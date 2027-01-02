import XCTest

final class ApplicationEventsTests: PiqueldUITest {
    private let reason = "The indexer service exited with status 1 before passing its health check."

    private func openEvents() {
        captureSampleFailure()
        app.launchEnvironment["PIQUELD_SAMPLE"] = "1"
        app.launch()
        tap("Sample installation")
        tap("Apps")
        tap("search")
        tap("Events")
    }

    func testFailureOpensItsDiagnostic() {
        openEvents()
        let failure = "search / production, Operation failed, \(reason)"
        XCTAssertTrue(element(failure).waitForExistence(timeout: 5))
        XCTAssertFalse(element("billing / production, Diagnostic").exists)
        XCTAssertFalse(element("Daemon, Configuration changed").exists)
        tap("Filter events")
        XCTAssertTrue(element("Failures").waitForExistence(timeout: 5))
        XCTAssertFalse(element("Daemon").exists)
        tap("Failures")
        XCTAssertTrue(element("search / production, Operation started").waitForNonExistence(timeout: 5))
        tap(failure)
        XCTAssertTrue(element("What to do, Check the indexer logs before retrying.").waitForExistence(timeout: 5))
    }

    func testRetryOpensItsDeployment() {
        openEvents()
        tap("search / production, Operation started, Retrying revision 5")
        XCTAssertTrue(element("What went wrong").waitForExistence(timeout: 5))
        XCTAssertTrue(element("Wait for healthy replicas, \(reason)").exists)
    }
}
