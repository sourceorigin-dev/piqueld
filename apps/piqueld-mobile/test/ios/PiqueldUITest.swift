import XCTest

@MainActor
class PiqueldUITest: XCTestCase {
    private(set) lazy var app = XCUIApplication(bundleIdentifier: "dev.piqueld.mobile")

    /// Attach only the failing screen of a synthetic sample workflow.
    func captureSampleFailure() {
        continueAfterFailure = false
        addTeardownBlock { @MainActor in
            guard let run = self.testRun, run.totalFailureCount > 0 else { return }
            let screenshot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
            screenshot.lifetime = .keepAlways
            screenshot.name = "sample-failure"
            self.add(screenshot)
        }
    }

    /// Match a label or the title of a row that also reads its detail and value.
    func element(_ label: String) -> XCUIElement {
        let predicate = NSPredicate(format: "label == %@ OR label BEGINSWITH %@", label, label + ", ")
        return app.descendants(matching: .any).matching(predicate).firstMatch
    }

    func tap(_ label: String, file: StaticString = #filePath, line: UInt = #line) {
        let target = element(label)
        guard target.waitForExistence(timeout: 10) else {
            return XCTFail("Missing \(label)", file: file, line: line)
        }
        target.tap()
    }
}
