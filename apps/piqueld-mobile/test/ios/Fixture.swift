import XCTest

extension PiqueldUITest {
    func fixtureValue(_ name: String) throws -> String {
        try XCTUnwrap(ProcessInfo.processInfo.environment["PIQUELD_\(name.uppercased())"])
    }

    @discardableResult
    func control(_ action: String) throws -> String {
        let endpoint = try fixtureValue("control")
        let url = try XCTUnwrap(URL(string: endpoint + action))
        let result = try String(contentsOf: url, encoding: .utf8)
        if !action.hasPrefix("writes/") {
            XCTAssertEqual(result, "ok", "Fixture action failed: \(action)")
        }
        return result
    }

    func beginSignIn(_ name: String) throws {
        tap(name == "alpha" ? "Sign in" : "Add profile")
        let address = app.textFields["Dashboard address"]
        XCTAssertTrue(address.waitForExistence(timeout: 10))
        address.tap()
        address.typeText(try fixtureValue(name) + "\n")
        XCTAssertTrue(element("Approve test profile").waitForExistence(timeout: 15))
    }

    func signIn(_ name: String = "alpha") throws {
        try beginSignIn(name)
        tap("Approve test profile")
        XCTAssertTrue(element("Profiles").waitForExistence(timeout: 30))
    }
}
