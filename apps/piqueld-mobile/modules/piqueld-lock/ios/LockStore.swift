import Foundation
import Security

/// Keep the lock on this device alongside the profiles, including across reinstalls.
enum LockStore {
    private static let key: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "dev.piqueld.mobile.lock",
        kSecAttrAccount as String: "policy"
    ]

    static func read() throws -> LockPolicy? {
        var query = key
        query[kSecReturnData as String] = true
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }
        return try PropertyListDecoder().decode(LockPolicy.self, from: data)
    }

    static func save(_ policy: LockPolicy?) throws {
        let status: OSStatus
        if let policy {
            let data = try PropertyListEncoder().encode(policy)
            let value = [kSecValueData as String: data]
            let updated = SecItemUpdate(key as CFDictionary, value as CFDictionary)
            if updated == errSecItemNotFound {
                var item = key
                item[kSecValueData as String] = data
                item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
                status = SecItemAdd(item as CFDictionary, nil)
            } else {
                status = updated
            }
        } else {
            status = SecItemDelete(key as CFDictionary)
        }
        guard status == errSecSuccess else {
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(status))
        }
    }
}
