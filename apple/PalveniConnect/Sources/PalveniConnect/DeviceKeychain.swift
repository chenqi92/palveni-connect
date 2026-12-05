import Foundation
import Security

/// Keeps this install's Palveni Connect identity and session in the keychain.
///
/// The device secret identifies the install on every node; it never leaves
/// the device. Items are stored "this device only", so a restored backup on
/// another device registers as a new device instead of cloning this one.
///
/// The owner's node lock key is the exception: it belongs to the person,
/// not the install, so it is kept in the iCloud Keychain and reaches all of
/// their devices (use the same `service` everywhere). It must never be sent
/// to the control server.
public struct DeviceKeychain: Sendable {
    public let service: String

    /// `service` separates apps (and control servers) that share a keychain
    /// access group, e.g. `"com.example.app.palveni-connect"`.
    public init(service: String) {
        self.service = service
    }

    /// The device secret, created on first use.
    public func deviceSecret() throws -> Data {
        if let existing = try read("device-secret") {
            return existing
        }
        let secret = try Data(generateDeviceSecret())
        try write("device-secret", secret)
        return secret
    }

    public func sessionToken() throws -> String? {
        try read("session-token").flatMap { String(data: $0, encoding: .utf8) }
    }

    public func setSessionToken(_ token: String?) throws {
        try write("session-token", token.map { Data($0.utf8) })
    }

    public func deviceId() throws -> String? {
        try read("device-id").flatMap { String(data: $0, encoding: .utf8) }
    }

    public func setDeviceId(_ id: String?) throws {
        try write("device-id", id.map { Data($0.utf8) })
    }

    // MARK: - Node lock key (synced between the owner's devices)

    /// The owner's lock key, if one was created on any of their devices.
    public func lockKey() throws -> ConnectLockKey? {
        try read("lock-key", synchronizable: true).map { try lockKeyFromSecret(secret: $0) }
    }

    /// The owner's lock key, created and stored in the iCloud Keychain the
    /// first time.
    public func lockKeyCreatingIfNeeded() throws -> ConnectLockKey {
        if let existing = try lockKey() {
            return existing
        }
        let key = try generateLockKey()
        try write("lock-key", key.secret, synchronizable: true)
        return key
    }

    /// Replaces the lock key (for example after rotating it), or removes it
    /// from every device of the owner with `nil`.
    public func setLockKey(_ secret: Data?) throws {
        try write("lock-key", secret, synchronizable: true)
    }

    // MARK: - Keychain access

    public struct KeychainError: Error, CustomStringConvertible {
        public let status: OSStatus
        public var description: String { "keychain error \(status)" }
    }

    private func query(_ account: String, synchronizable: Bool) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        if synchronizable {
            query[kSecAttrSynchronizable as String] = true
        }
        return query
    }

    private func read(_ account: String, synchronizable: Bool = false) throws -> Data? {
        var request = query(account, synchronizable: synchronizable)
        request[kSecReturnData as String] = true
        request[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &result)
        switch status {
        case errSecSuccess: return result as? Data
        case errSecItemNotFound: return nil
        default: throw KeychainError(status: status)
        }
    }

    private func write(_ account: String, _ value: Data?, synchronizable: Bool = false) throws {
        let deleted = SecItemDelete(query(account, synchronizable: synchronizable) as CFDictionary)
        guard deleted == errSecSuccess || deleted == errSecItemNotFound else {
            throw KeychainError(status: deleted)
        }
        guard let value else { return }
        var item = query(account, synchronizable: synchronizable)
        item[kSecValueData as String] = value
        // Synced items cannot be "this device only".
        item[kSecAttrAccessible as String] = synchronizable
            ? kSecAttrAccessibleAfterFirstUnlock
            : kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(item as CFDictionary, nil)
        guard status == errSecSuccess else { throw KeychainError(status: status) }
    }
}

extension ConnectClient {
    /// A client for `controlURL` using the identity and session kept in `keychain`.
    /// `alternateURLs` are other entries to the same control server, used when
    /// `controlURL` cannot be reached (for example from a network where it is blocked).
    public static func restore(
        controlURL: String,
        alternateURLs: [String] = [],
        keychain: DeviceKeychain
    ) throws -> ConnectClient {
        let secret = try keychain.deviceSecret()
        let client = alternateURLs.isEmpty
            ? try ConnectClient(controlUrl: controlURL, deviceSecret: secret)
            : try ConnectClient.withAlternates(
                controlUrl: controlURL, alternateUrls: alternateURLs, deviceSecret: secret
            )
        client.setSession(token: try keychain.sessionToken())
        client.setDeviceId(deviceId: try keychain.deviceId())
        return client
    }

    /// Signs in, registers this install (once per account) and saves both in `keychain`.
    @discardableResult
    public func signIn(
        username: String,
        password: String,
        deviceName: String,
        platform: String?,
        keychain: DeviceKeychain
    ) async throws -> ConnectSession {
        let session = try await login(username: username, password: password)
        try keychain.setSessionToken(session.token)
        let device = try await registerDevice(name: deviceName, platform: platform)
        try keychain.setDeviceId(device.id)
        return session
    }

    /// Creates an account, registers this install and saves both in `keychain`.
    ///
    /// `inviteCode` is a registration channel's code: required while the
    /// server's registration is closed (`serverInfo().invites` says whether
    /// to ask for one), optional while it is open.
    @discardableResult
    public func signUp(
        username: String,
        password: String,
        inviteCode: String? = nil,
        deviceName: String,
        platform: String?,
        keychain: DeviceKeychain
    ) async throws -> ConnectSession {
        let session = try await signUp(username: username, password: password, inviteCode: inviteCode)
        try keychain.setSessionToken(session.token)
        let device = try await registerDevice(name: deviceName, platform: platform)
        try keychain.setDeviceId(device.id)
        return session
    }

    /// Signs out and forgets the session (the device secret stays).
    public func signOut(keychain: DeviceKeychain) async {
        try? await logout()
        try? keychain.setSessionToken(nil)
        try? keychain.setDeviceId(nil)
    }

    /// Deletes the signed-in account on the server with everything that
    /// belongs to it (its devices, its nodes and their shares, the shares it
    /// holds, its links to other services), then forgets the session and the
    /// device id as `signOut` does. The device secret and the owner's lock key
    /// stay. Throws when the server refuses, and nothing is deleted then; a
    /// `ConnectError.Server` with status 409 means this is the server's last
    /// administrator.
    public func deleteAccount(keychain: DeviceKeychain) async throws {
        try await deleteAccount()
        try? keychain.setSessionToken(nil)
        try? keychain.setDeviceId(nil)
    }

    /// Certifies this install with the owner's lock key and presents the
    /// certificate on every tunnel opened from now on. Returns it, so the app
    /// can keep it with its other certificates.
    @discardableResult
    public func certifyThisDevice(with lockKey: ConnectLockKey, label: String) throws -> String {
        let certificate = try signDeviceCertificate(
            lockSecret: lockKey.secret,
            devicePublicKey: devicePublicKey(),
            label: label,
            services: [],
            nodes: [],
            expiresAt: nil
        )
        setCertificates(certificates: [certificate])
        return certificate
    }
}
