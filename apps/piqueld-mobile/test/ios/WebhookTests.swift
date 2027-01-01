import XCTest

@MainActor
final class WebhookTests: PiqueldUITest {
    private func openWebhooks() {
        continueAfterFailure = false
        app.launchEnvironment["PIQUELD_SAMPLE"] = "1"
        app.launch()
        tap("Sample installation")
        tap("Server")
        tap("Webhooks")
    }

    func testFailedDeliveryWarnsAboutDuplicates() {
        openWebhooks()
        tap("Delivery history")
        tap("on-call")
        XCTAssertTrue(element("Retry delivery").waitForExistence(timeout: 5))
        XCTAssertTrue(element("on-call").label.contains("HTTP 410 Gone"))
        tap("Retry delivery")
        XCTAssertTrue(app.alerts.staticTexts.containing(
            NSPredicate(format: "label CONTAINS %@", "could send a duplicate")
        ).firstMatch.waitForExistence(timeout: 5))
        tap("Done")
        tap("releases")
        XCTAssertTrue(element("Retry delivery").waitForNonExistence(timeout: 5))
    }

    func testSavedWebhookHasAnEmptySecureField() {
        openWebhooks()
        tap("on-call")
        let url = app.secureTextFields["Webhook URL"]
        XCTAssertTrue(url.waitForExistence(timeout: 5))
        XCTAssertEqual(url.placeholderValue, "Unchanged")
        let value = url.value as? String ?? ""
        XCTAssertTrue(value.isEmpty || value == url.placeholderValue)
        XCTAssertTrue(element("Send test").exists)
    }

    func testConfiguredDestinationIsReadOnly() {
        openWebhooks()
        tap("releases")
        XCTAssertTrue(element("Kind").waitForExistence(timeout: 5))
        XCTAssertFalse(element("Save destination").exists)
        XCTAssertFalse(element("Webhook URL").exists)
        XCTAssertFalse(element("Send test").exists)
    }
}
