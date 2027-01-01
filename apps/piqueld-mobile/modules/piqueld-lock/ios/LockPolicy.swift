import Foundation

/// The device-wide preference. A missing enrollment requires the device passcode.
struct LockPolicy: Codable, Equatable {
    let seconds: Int
    let enrollment: Data?

    func allowsBiometrics(_ current: Data?) -> Bool {
        enrollment != nil && enrollment == current
    }

    func requiresUnlock(after elapsed: Duration, enrollment current: Data?) -> Bool {
        elapsed >= .seconds(seconds) || enrollment != current
    }
}
