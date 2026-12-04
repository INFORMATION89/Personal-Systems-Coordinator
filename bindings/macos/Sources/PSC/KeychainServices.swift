import Foundation
import Security

/// Stores PSC's credentials under an app-specific Keychain service.
public final class KeychainServices: PlatformServices {
    private let service: String
    private let offline: @Sendable () -> Bool

    public init(service: String, offline: @escaping @Sendable () -> Bool = { false }) {
        self.service = service
        self.offline = offline
    }

    public func isOffline() -> Bool { offline() }

    public func loadGithubCredential(connection: String) -> CredentialLookup {
        var query = lookup(connection)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var value: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &value)
        if status == errSecItemNotFound { return .missing }
        guard status == errSecSuccess,
              let data = value as? Data,
              let record = try? JSONDecoder().decode(StoredCredential.self, from: data) else {
            return .unavailable
        }
        return .available(credential: record.credential)
    }

    public func saveGithubCredential(connection: String, credential: GitHubCredential) -> Bool {
        guard let data = try? JSONEncoder().encode(StoredCredential(credential)) else { return false }
        let query = lookup(connection)
        let update = [kSecValueData as String: data] as CFDictionary
        switch SecItemUpdate(query as CFDictionary, update) {
        case errSecSuccess:
            return true
        case errSecItemNotFound:
            var item = query
            item[kSecValueData as String] = data
            item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            let status = SecItemAdd(item as CFDictionary, nil)
            if status == errSecDuplicateItem {
                return SecItemUpdate(query as CFDictionary, update) == errSecSuccess
            }
            return status == errSecSuccess
        default:
            return false
        }
    }

    public func deleteGithubCredential(connection: String) -> Bool {
        let status = SecItemDelete(lookup(connection) as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }

    private func lookup(_ connection: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecUseDataProtectionKeychain as String: true,
            kSecAttrService as String: service,
            kSecAttrAccount as String: connection,
            kSecAttrSynchronizable as String: false,
        ]
    }
}

struct StoredCredential: Codable {
    let accessToken: String
    let refreshToken: String?
    let expiresAt: UInt64?

    init(_ credential: GitHubCredential) {
        accessToken = credential.accessToken
        refreshToken = credential.refreshToken
        expiresAt = credential.expiresAt
    }

    var credential: GitHubCredential {
        GitHubCredential(accessToken: accessToken, refreshToken: refreshToken, expiresAt: expiresAt)
    }
}
