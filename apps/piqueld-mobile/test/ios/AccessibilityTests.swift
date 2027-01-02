import UIKit
import XCTest

@MainActor
final class AccessibilityTests: PiqueldUITest {
    func testOnboardingAndAddressCorrection() throws {
        try exercise {
            try audit("Welcome")
            let signIn = button("Sign in")
            try assertOrder("Welcome to piqueld", "Sign in", "Just looking?")
            signIn.tap()

            let form = app.scrollViews.containing(.textField, identifier: "Dashboard address").firstMatch
            let address = control(form.textFields["Dashboard address"])
            let submit = form.buttons["Sign in"]
            XCTAssertTrue(submit.exists)
            XCTAssertFalse(submit.isEnabled)
            address.tap()
            address.typeText("http://127.0.0.1")
            form.staticTexts["Dashboard address"].firstMatch.tap()
            control(submit).tap()
            let error = element("The dashboard's address must start with https://.")
            XCTAssertTrue(error.waitForExistence(timeout: 5))
            try audit("Invalid dashboard address")
            app.typeText("2")
            XCTAssertEqual(address.value as? String, "http://127.0.0.12")
            XCTAssertFalse(error.exists)
        }
    }

    func testReturningFromInvitationRestoresAddressFocus() {
        continueAfterFailure = false
        app.launch()
        button("Sign in").tap()
        button("I have an invitation or passkey link").tap()
        let link = control(app.secureTextFields["Private link"])
        link.tap()
        link.typeText("https://127.0.0.1:1/dashboard/auth#invite=sample")
        button("Continue in dashboard").tap()
        let done = app.buttons["Done"]
        XCTAssertTrue(done.waitForExistence(timeout: 10))
        done.tap()

        let address = control(app.textFields["Dashboard address"])
        XCTAssertEqual(address.value as? String, "https://127.0.0.1:1")
        app.typeText("2")
        XCTAssertEqual(address.value as? String, "https://127.0.0.1:12")
    }

    func testHomeAndFailedDeployment() throws {
        try exercise {
            openSample()
            let search = button("search, production Failed")
            XCTAssertTrue(app.tabBars.buttons["Home"].isSelected)
            for label in ["Exit sample", "Reset sample"] {
                let action = app.buttons[label]
                XCTAssertTrue(action.isHittable && action.isEnabled, label)
            }
            try audit("Home")
            let failure = button("search / production, Deployment failed")
            XCTAssertTrue(failure.label.contains("indexer service exited with status 1"))
            try assertOrder(search.label, "Needs attention", failure.label)
            try audit("Needs attention")
            failure.tap()

            let reason = element(
                "Wait for healthy replicas, The indexer service exited with status 1 before passing its health check."
            )
            XCTAssertTrue(reason.waitForExistence(timeout: 5))
            try audit("Failed deployment")
            let logs = button("Service logs")
            let build = button("Build output")
            XCTAssertFalse(logs.frame.intersects(build.frame))
            try assertOrder("What went wrong", reason.label, "Service logs", "Build output")
            try audit("Failure actions")
        }
    }

    func testServiceEditorAndConfirmation() throws {
        try exercise {
            openSample()
            button("billing").tap()
            button("Manifest, Revision 5").tap()
            button("Add service").tap()
            let name = control(app.textFields["Name"])
            XCTAssertFalse(app.buttons["Add service"].isEnabled)
            try audit("New service")
            name.tap()
            name.typeText("worker")
            let image = control(app.textFields["Container image"])
            image.tap()
            image.typeText("worker:1")
            let add = button("Add service")
            try audit("Ready to add service")
            add.tap()

            XCTAssertTrue(element("Add worker?").waitForExistence(timeout: 5))
            XCTAssertTrue(app.staticTexts.matching(
                NSPredicate(format: "label CONTAINS %@ AND label CONTAINS %@",
                            "worker:1", "Sample only. No changes will be sent.")
            ).firstMatch.exists)
            try audit("Confirm new service")
            _ = button("Add")
            button("Cancel").tap()
            XCTAssertTrue(name.waitForExistence(timeout: 5))
            XCTAssertEqual(name.value as? String, "worker")
        }
    }

    func testTerminalControls() throws {
        try exercise {
            openSample()
            button("billing").tap()
            button("production, Promoted from staging").tap()
            button("Terminal").tap()
            button("api").tap()
            dismissKeyboardTip()
            let back = button("Back to environment")
            let keyboard = button("Toggle keyboard")
            let menu = button("Terminal options")
            XCTAssertLessThanOrEqual(back.frame.maxX, keyboard.frame.minX)
            XCTAssertLessThanOrEqual(keyboard.frame.maxX, menu.frame.minX)
            XCTAssertTrue(element("Terminal 1, api").waitForExistence(timeout: 5))
            try audit("Terminal")
            menu.tap()
            tap("Find in terminal")
            let previous = button("Previous match")
            let next = button("Next match")
            let done = button("Done finding")
            XCTAssertLessThanOrEqual(previous.frame.maxX, next.frame.minX)
            XCTAssertLessThanOrEqual(next.frame.maxX, done.frame.minX)
            try audit("Find in terminal")
            done.tap()
            button("Back to environment").tap()
            XCTAssertTrue(element("Open a shell").waitForExistence(timeout: 5))
        }
    }

    private func dismissKeyboardTip() {
        let tip = app.staticTexts.matching(
            NSPredicate(format: "label BEGINSWITH %@", "Speed up your typing by sliding your finger")
        ).firstMatch
        guard tip.waitForExistence(timeout: 3) else { return }
        app.buttons["Continue"].tap()
        let dismissed = expectation(for: NSPredicate(format: "exists == false"), evaluatedWith: tip)
        wait(for: [dismissed], timeout: 5)
    }

    private func exercise(_ workflow: () throws -> Void) throws {
        captureSampleFailure()
        let device = XCUIDevice.shared
        let original = device.appearance
        defer { device.appearance = original }
        var standardHeight: CGFloat = 0
        for (appearance, size) in [(XCUIDevice.Appearance.light, UIContentSizeCategory.large),
                                   (.dark, .accessibilityLarge)] {
            try XCTContext.runActivity(named: "\(appearance), \(size.rawValue)") { _ in
                device.appearance = appearance
                app.launchArguments = ["-UIPreferredContentSizeCategoryName", size.rawValue]
                app.launch()
                XCTAssertLessThanOrEqual(app.frame.width, 375, "Run on the iPhone SE simulator")
                let welcome = app.staticTexts["Welcome to piqueld"].firstMatch
                XCTAssertTrue(welcome.waitForExistence(timeout: 10))
                if size == .large {
                    standardHeight = welcome.frame.height
                } else {
                    XCTAssertGreaterThan(welcome.frame.height, standardHeight, "Dynamic Type did not enlarge the heading")
                }
                try workflow()
            }
        }
    }

    private func openSample() {
        button("Sample installation").tap()
        XCTAssertTrue(element("Needs attention").waitForExistence(timeout: 10))
    }

    private func audit(_ screen: String) throws {
        try XCTContext.runActivity(named: screen) { _ in
            try app.performAccessibilityAudit()
        }
    }

    private func assertOrder(_ labels: String...) throws {
        func readingOrder(_ item: any XCUIElementSnapshot) -> [String] {
            let children = item.children.flatMap { readingOrder($0) }
            guard labels.contains(item.label), !children.contains(item.label) else { return children }
            return [item.label] + children
        }
        let snapshot = try app.snapshot()
        XCTAssertEqual(readingOrder(snapshot), labels)
    }

    private func button(_ label: String, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        let target = control(element(label), file: file, line: line)
        XCTAssertEqual(target.elementType, .button, label, file: file, line: line)
        return target
    }

    private var viewport: CGRect {
        let navigation = app.navigationBars.firstMatch
        let top = navigation.exists ? navigation.frame.maxY : app.frame.minY
        let bottom = [app.keyboards.firstMatch, app.tabBars.firstMatch]
            .filter { $0.exists }.map { $0.frame.minY }.min() ?? app.frame.maxY
        return CGRect(x: app.frame.minX, y: top, width: app.frame.width, height: bottom - top)
    }

    /// Scroll the whole action into view, including the part behind a tab bar or keyboard.
    private func control(_ target: XCUIElement, file: StaticString = #filePath, line: UInt = #line) -> XCUIElement {
        guard target.waitForExistence(timeout: 10) else {
            XCTFail("Missing control: \(target)", file: file, line: line)
            return target
        }
        let label = target.label
        XCTAssertTrue(target.isEnabled, label, file: file, line: line)
        var visible = viewport
        for _ in 0..<6 {
            let overflow = target.frame.maxY - visible.maxY
            if overflow <= 0 { break }
            let start = app.coordinate(withNormalizedOffset: .zero)
                .withOffset(CGVector(dx: visible.midX, dy: visible.maxY - 30))
            let distance = min(overflow + 30, visible.height * 0.6)
            let end = start.withOffset(CGVector(dx: 0, dy: -distance))
            start.press(forDuration: 0.1, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: 0.2)
            visible = viewport
        }
        let frame = target.frame
        XCTAssertTrue(target.isHittable && visible.contains(frame),
                      "Clipped or unreachable: \(label) \(frame) in \(visible)", file: file, line: line)
        XCTAssertGreaterThanOrEqual(min(frame.width, frame.height), 44, label, file: file, line: line)
        return target
    }
}
