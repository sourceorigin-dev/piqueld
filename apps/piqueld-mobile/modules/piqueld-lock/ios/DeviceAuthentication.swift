import LocalAuthentication
import Security

/// One prompt, invalidated if the app enters the background.
final class DeviceAuthentication {
    private let context = LAContext()

    enum Method {
        case setup, biometrics, passcode
    }

    var enrollment: Data? {
        #if targetEnvironment(simulator) && PIQUELD_UI_TESTS
        if let value = ProcessInfo.processInfo.environment["PIQUELD_TEST_ENROLLMENT"] {
            return Data(value.utf8)
        }
        #endif
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        else { return nil }
        if #available(iOS 18, *) { return context.domainState.biometry.stateHash }
        return context.evaluatedPolicyDomainState
    }

    func cancel() {
        context.invalidate()
    }

    func authenticate(_ method: Method) async throws -> Bool {
        #if targetEnvironment(simulator) && PIQUELD_UI_TESTS
        let environment = ProcessInfo.processInfo.environment
        if environment["PIQUELD_TEST_ENROLLMENT"] != nil {
            return method != .biometrics || environment["PIQUELD_TEST_CANCEL"] == nil
        }
        #endif
        let reason = "Unlock your saved profiles."
        switch method {
        case .setup:
            return try await context.evaluatePolicy(
                .deviceOwnerAuthentication, localizedReason: "Turn on app lock for all profiles."
            )
        case .biometrics:
            context.localizedFallbackTitle = ""
            return try await context.evaluatePolicy(
                .deviceOwnerAuthenticationWithBiometrics, localizedReason: reason
            )
        case .passcode:
            guard let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .devicePasscode, nil
            ) else { return false }
            return try await context.evaluateAccessControl(
                access, operation: .useItem, localizedReason: reason
            )
        }
    }
}
