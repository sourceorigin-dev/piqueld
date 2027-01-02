import XCTest

final class SampleRecoveryTests: PiqueldUITest {
    func testRepairIndexerAndReset() {
        captureSampleFailure()
        app.launchEnvironment["PIQUELD_SAMPLE"] = "1"
        app.launch()
        tap("Sample installation")
        XCTAssertTrue(element("Exit sample").waitForExistence(timeout: 10))
        XCTAssertFalse(element("Profiles").exists)
        XCTAssertFalse(element("Add profile").exists)

        if !element("search / production").isHittable { app.swipeUp() }
        tap("search / production")
        tap("Service logs")
        let output = app.descendants(matching: .any)
        XCTAssertTrue(output.matching(NSPredicate(format: "label CONTAINS %@", "/data is read-only"))
            .firstMatch.waitForExistence(timeout: 5))
        tap("Output options")
        XCTAssertTrue(element("Stream").waitForExistence(timeout: 5))
        XCTAssertFalse(element("Share output").exists)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.8)).tap()

        tap("Edit volume mount")
        let readOnly = app.switches["Read-only"]
        XCTAssertTrue(readOnly.waitForExistence(timeout: 5))
        XCTAssertEqual(readOnly.value as? String, "1")
        readOnly.tap()
        tap("Save mount")
        tap("Save")
        tap("Deploy revision 6")
        tap("Deploy")
        let success = NSPredicate(format: "label CONTAINS %@ AND label CONTAINS %@",
                                  "Succeeded", "Revision 6")
        XCTAssertTrue(output.matching(success).firstMatch.waitForExistence(timeout: 5))
        tap("Home")
        XCTAssertTrue(element("search, production Running").waitForExistence(timeout: 5))
        tap("Reset sample")
        tap("Reset")
        XCTAssertTrue(element("search, production Failed").waitForExistence(timeout: 5))
        tap("Exit sample")
        XCTAssertTrue(element("Sample installation").waitForExistence(timeout: 5))
    }
}
