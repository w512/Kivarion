import Foundation
import LocalAuthentication
import Security

enum BiometricError: Error, Equatable {
    /// The person dismissed the prompt; nothing to report.
    case cancelled
    /// No Touch ID on this Mac, none enrolled, or locked out.
    case unavailable
    /// Nothing is saved for this database, or the item no longer opens
    /// because the enrolled fingerprints changed.
    case missing
    case failed(Int32)
}

/// Saved master passwords. Every call that reveals or stores a password needs
/// a Touch ID confirmation. Implementations block while the prompt is shown,
/// so they are called off the main thread.
protocol BiometricStore: AnyObject, Sendable {
    var available: Bool { get }
    /// Where passwords are kept, in words, for Settings.
    var storage: String { get }
    func save(_ secret: String, account: String) async throws
    func load(account: String) async throws -> String
    func delete(account: String)
    @discardableResult func deleteAll() -> Bool
}

/// Keychain items of this client only. The app has the bundle identifier of
/// Kivarion 1.8 but not its service ("Kivarion") or keychain group, so neither
/// queries nor deletion can reach the passwords saved by the old client.
///
/// A build signed with a provisioning profile keeps passwords in the data
/// protection keychain behind `biometryCurrentSet`: the Secure Enclave asks
/// for Touch ID, and a change of enrolled fingerprints invalidates them.
/// Without that entitlement (development builds) the login keychain is used
/// and this class asks for Touch ID before every read and write.
final class KeychainBiometrics: BiometricStore, @unchecked Sendable {
    static let service = "us.blokhin.kivarion"
    let service: String
    /// A file keychain for tests; nil means the user's keychains.
    let keychain: SecKeychain?
    let authorize: @Sendable (String) async throws -> Void
    let biometrics: @Sendable () -> Bool

    init(
        service: String = KeychainBiometrics.service, keychain: SecKeychain? = nil,
        authorize: @escaping @Sendable (String) async throws -> Void = { try await KeychainBiometrics.evaluate($0) },
        biometrics: @escaping @Sendable () -> Bool = { KeychainBiometrics.enrolled() }
    ) {
        self.service = service
        self.keychain = keychain
        self.authorize = authorize
        self.biometrics = biometrics
    }

    var available: Bool { biometrics() }

    static func enrolled() -> Bool {
        LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    }

    static func evaluate(_ reason: String) async throws {
        do {
            _ = try await LAContext().evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason)
        } catch let error as LAError {
            throw map(error)
        }
    }

    static func map(_ error: LAError) -> BiometricError {
        switch error.code {
        case .userCancel, .appCancel, .systemCancel, .userFallback: return .cancelled
        case .biometryNotAvailable, .biometryNotEnrolled, .biometryLockout, .passcodeNotSet: return .unavailable
        default: return .failed(Int32(error.errorCode))
        }
    }

    /// The data protection keychain needs a keychain group in the signed
    /// entitlements; reading an absent item does not tell, so ask the task.
    private var protectedStore: Bool {
        guard keychain == nil, let task = SecTaskCreateFromSelf(nil) else { return false }
        let groups = SecTaskCopyValueForEntitlement(task, "keychain-access-groups" as CFString, nil)
        return ((groups as? [String]) ?? []).isEmpty == false
    }

    var storage: String {
        protectedStore
            ? "Data protection keychain, unlocked by Touch ID"
            : "Login keychain, confirmed by Touch ID (development build)"
    }

    private func base(account: String?, protected: Bool) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
        ]
        if let account { query[kSecAttrAccount as String] = account }
        if protected {
            query[kSecUseDataProtectionKeychain as String] = true
        } else if let keychain {
            query[kSecMatchSearchList as String] = [keychain]
        }
        return query
    }

    func save(_ secret: String, account: String) async throws {
        try await authorize("save the master password of this database for Touch ID")
        delete(account: account)
        let data = Data(secret.utf8)
        if keychain == nil {
            var error: Unmanaged<CFError>?
            guard
                let access = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .biometryCurrentSet, &error)
            else { throw BiometricError.failed(errSecParam) }
            var item = base(account: account, protected: true)
            item[kSecAttrAccessControl as String] = access
            item[kSecValueData as String] = data
            let status = SecItemAdd(item as CFDictionary, nil)
            if status == errSecSuccess { return }
            if status != errSecMissingEntitlement { throw BiometricError.failed(status) }
        }
        var item = base(account: account, protected: false)
        item.removeValue(forKey: kSecMatchSearchList as String)
        if let keychain { item[kSecUseKeychain as String] = keychain }
        item[kSecValueData as String] = data
        let status = SecItemAdd(item as CFDictionary, nil)
        guard status == errSecSuccess else { throw BiometricError.failed(status) }
    }

    func load(account: String) async throws -> String {
        if keychain == nil {
            let context = LAContext()
            context.localizedReason = "unlock this database"
            var query = base(account: account, protected: true)
            query[kSecReturnData as String] = true
            query[kSecUseAuthenticationContext as String] = context
            var result: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &result)
            switch status {
            case errSecSuccess:
                guard let data = result as? Data, let text = String(data: data, encoding: .utf8) else {
                    throw BiometricError.failed(errSecDecode)
                }
                return text
            case errSecUserCanceled: throw BiometricError.cancelled
            case errSecItemNotFound, errSecMissingEntitlement: break
            case errSecAuthFailed: throw BiometricError.missing
            default: throw BiometricError.failed(status)
            }
        }
        var query = base(account: account, protected: false)
        query[kSecReturnData as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status != errSecItemNotFound else { throw BiometricError.missing }
        guard status == errSecSuccess, let data = result as? Data else { throw BiometricError.failed(status) }
        try await authorize("unlock this database")
        guard let text = String(data: data, encoding: .utf8) else { throw BiometricError.failed(errSecDecode) }
        return text
    }

    @discardableResult private func remove(_ query: [String: Any]) -> Bool {
        // The login keychain removes one match per call.
        for _ in 0..<1000 {
            let status=SecItemDelete(query as CFDictionary)
            if status != errSecSuccess { return status == errSecItemNotFound }
        }
        return false
    }

    func delete(account: String) {
        if keychain == nil { remove(base(account: account, protected: true)) }
        remove(base(account: account, protected: false))
    }

    /// Writes, finds and removes a throwaway protected item, and looks for
    /// items of Kivarion 1.8. Reads attributes only, so no prompt appears.
    static func selfTest() -> String {
        let store = KeychainBiometrics()
        guard store.protectedStore else { return "FAIL: no keychain group in the entitlements" }
        var error: Unmanaged<CFError>?
        guard
            let access = SecAccessControlCreateWithFlags(
                nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .biometryCurrentSet, &error)
        else { return "FAIL: access control" }
        var item = store.base(account: "kivarion-selftest", protected: true)
        store.remove(item)
        item[kSecAttrAccessControl as String] = access
        item[kSecValueData as String] = Data("test".utf8)
        let added = SecItemAdd(item as CFDictionary, nil)
        guard added == errSecSuccess else { return "FAIL: add \(added)" }
        // Without Touch ID the item cannot be read, not even its attributes.
        var query = store.base(account: "kivarion-selftest", protected: true)
        query[kSecReturnAttributes as String] = true
        let quiet = LAContext()
        quiet.interactionNotAllowed = true
        query[kSecUseAuthenticationContext as String] = quiet
        let locked = SecItemCopyMatching(query as CFDictionary, nil)
        store.remove(store.base(account: "kivarion-selftest", protected: true))
        let removed = SecItemCopyMatching(query as CFDictionary, nil)
        // An unprotected item shows which group new items go to.
        var plain = store.base(account: "kivarion-selftest-plain", protected: true)
        plain[kSecValueData as String] = Data("test".utf8)
        SecItemAdd(plain as CFDictionary, nil)
        var lookup = store.base(account: "kivarion-selftest-plain", protected: true)
        lookup[kSecReturnAttributes as String] = true
        var result: CFTypeRef?
        SecItemCopyMatching(lookup as CFDictionary, &result)
        let group = (result as? [String: Any])?[kSecAttrAccessGroup as String] as? String ?? "?"
        store.remove(store.base(account: "kivarion-selftest-plain", protected: true))
        var legacy: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "Kivarion",
            kSecUseDataProtectionKeychain as String: true, kSecReturnAttributes as String: true,
            kSecMatchLimit as String: kSecMatchLimitAll,
        ]
        let context = LAContext()
        context.interactionNotAllowed = true
        legacy[kSecUseAuthenticationContext as String] = context
        var old: CFTypeRef?
        let oldStatus = SecItemCopyMatching(legacy as CFDictionary, &old)
        return [
            "add: \(added == errSecSuccess ? "ok" : String(added))",
            "read without Touch ID: \(locked == errSecAuthFailed ? "refused" : String(locked))",
            "keychain group: \(group)",
            "remove: \(removed == errSecItemNotFound ? "ok" : String(removed))",
            "Kivarion 1.8 items visible: \(oldStatus == errSecItemNotFound ? "none" : String(oldStatus))",
        ].joined(separator: "\n")
    }

    /// Every password saved by this client, including those of databases
    /// that were moved or renamed. Other services are never matched.
    @discardableResult func deleteAll() -> Bool {
        let protectedRemoved = keychain != nil || remove(base(account:nil,protected:true))
        let loginRemoved = remove(base(account:nil,protected:false))
        return loginRemoved && (protectedRemoved || !protectedStore)
    }
}
