package com.palveni.connect

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import uniffi.palveni_connect_ffi.ConnectClient
import uniffi.palveni_connect_ffi.ConnectLockKey
import uniffi.palveni_connect_ffi.ConnectSession
import uniffi.palveni_connect_ffi.generateDeviceSecret
import uniffi.palveni_connect_ffi.generateLockKey
import uniffi.palveni_connect_ffi.lockKeyFromSecret
import uniffi.palveni_connect_ffi.signDeviceCertificate
import java.io.File
import java.security.KeyStore
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.ConcurrentHashMap
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Abstract byte-value backing store so [DeviceKeychain] works against both
 * Android Keystore hardware-backed disk storage and in-memory unit tests.
 */
interface KeyValueVault {
    fun read(key: String): ByteArray?
    fun write(key: String, value: ByteArray?)
}

internal class AesGcmEnvelope(private val secretKey: SecretKey) {
    private val random = SecureRandom()

    fun seal(plaintext: ByteArray, aad: ByteArray): ByteArray {
        val iv = ByteArray(12).also(random::nextBytes)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, secretKey, GCMParameterSpec(128, iv))
        cipher.updateAAD(aad)
        val body = cipher.doFinal(plaintext)
        return iv + body
    }

    fun open(blob: ByteArray, aad: ByteArray): ByteArray {
        require(blob.size > 12) { "Truncated encrypted blob" }
        val iv = blob.copyOfRange(0, 12)
        val ciphertext = blob.copyOfRange(12, blob.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, secretKey, GCMParameterSpec(128, iv))
        cipher.updateAAD(aad)
        return cipher.doFinal(ciphertext)
    }
}

internal class AndroidKeystoreVault(
    context: Context,
    private val service: String
) : KeyValueVault {
    private val dir: File = File(context.noBackupFilesDir, "palveni_connect/${sanitize(service)}").apply {
        mkdirs()
    }
    private val alias = "com.palveni.connect.vault.${sanitize(service)}"
    private val lock = Any()

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val existing = ks.getEntry(alias, null) as? KeyStore.SecretKeyEntry
        if (existing != null) return existing.secretKey

        val keyGen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(false)
            .build()
        keyGen.init(spec)
        return keyGen.generateKey()
    }

    override fun read(key: String): ByteArray? = synchronized(lock) {
        val file = File(dir, "${sanitize(key)}.bin")
        if (!file.exists()) return null
        val blob = file.readBytes()
        return runCatching {
            AesGcmEnvelope(getOrCreateKey()).open(blob, "$service:$key".toByteArray(Charsets.UTF_8))
        }.getOrNull()
    }

    override fun write(key: String, value: ByteArray?) = synchronized(lock) {
        val file = File(dir, "${sanitize(key)}.bin")
        if (value == null) {
            file.delete()
            return
        }
        val sealed = AesGcmEnvelope(getOrCreateKey())
            .seal(value, "$service:$key".toByteArray(Charsets.UTF_8))
        val tmp = File(dir, "${sanitize(key)}.bin.tmp")
        tmp.writeBytes(sealed)
        if (!tmp.renameTo(file)) {
            file.writeBytes(sealed)
            tmp.delete()
        }
    }

    private fun sanitize(raw: String): String =
        raw.replace(Regex("[^a-zA-Z0-9._-]"), "_")
}

class InMemoryVault : KeyValueVault {
    private val map = ConcurrentHashMap<String, ByteArray>()

    override fun read(key: String): ByteArray? = map[key]?.clone()

    override fun write(key: String, value: ByteArray?) {
        if (value == null) map.remove(key) else map[key] = value.clone()
    }
}

/**
 * Android counterpart to Apple's `DeviceKeychain`: persists this install's
 * Ed25519 device secret, session token, device ID, owner node-lock key and
 * device certificates encrypted under an Android Keystore 256-bit AES-GCM key
 * inside `noBackupFilesDir` ("this device only").
 */
class DeviceKeychain(
    private val vault: KeyValueVault,
    private val secretGenerator: () -> ByteArray = { generateDeviceSecret() }
) {
    constructor(
        context: Context,
        service: String = "com.palveni.connect"
    ) : this(AndroidKeystoreVault(context.applicationContext, service))

    @Synchronized
    fun deviceSecret(): ByteArray {
        vault.read(KEY_DEVICE_SECRET)?.let { return it }
        val created = secretGenerator()
        vault.write(KEY_DEVICE_SECRET, created)
        return created
    }

    fun sessionToken(): String? =
        vault.read(KEY_SESSION_TOKEN)?.toString(Charsets.UTF_8)

    fun setSessionToken(token: String?) {
        vault.write(KEY_SESSION_TOKEN, token?.toByteArray(Charsets.UTF_8))
    }

    fun deviceId(): String? =
        vault.read(KEY_DEVICE_ID)?.toString(Charsets.UTF_8)

    fun setDeviceId(id: String?) {
        vault.write(KEY_DEVICE_ID, id?.toByteArray(Charsets.UTF_8))
    }

    fun lockKey(): ConnectLockKey? =
        vault.read(KEY_LOCK_KEY)?.let { lockKeyFromSecret(it) }

    @Synchronized
    fun lockKeyCreatingIfNeeded(): ConnectLockKey {
        lockKey()?.let { return it }
        val generated = generateLockKey()
        vault.write(KEY_LOCK_KEY, generated.secret)
        return generated
    }

    fun setLockKey(secret: ByteArray?) {
        vault.write(KEY_LOCK_KEY, secret)
    }

    fun certificates(): List<String> {
        val raw = vault.read(KEY_CERTIFICATES)?.toString(Charsets.UTF_8) ?: return emptyList()
        return raw.lines().map(String::trim).filter(String::isNotEmpty)
    }

    fun setCertificates(certs: List<String>) {
        if (certs.isEmpty()) {
            vault.write(KEY_CERTIFICATES, null)
        } else {
            val encoded = certs.map(String::trim).filter(String::isNotEmpty).joinToString("\n")
            vault.write(KEY_CERTIFICATES, encoded.toByteArray(Charsets.UTF_8))
        }
    }

    companion object {
        private const val KEY_DEVICE_SECRET = "device-secret"
        private const val KEY_SESSION_TOKEN = "session-token"
        private const val KEY_DEVICE_ID = "device-id"
        private const val KEY_LOCK_KEY = "lock-key"
        private const val KEY_CERTIFICATES = "certificates"
    }
}

/**
 * Syncs Android system DNS servers from [ConnectivityManager] into
 * [ConnectClient.setDnsServers] and triggers [ConnectClient.networkChanged] on
 * Wi-Fi / Cellular network switches.
 */
class ConnectNetworkObserver(
    context: Context,
    private val client: ConnectClient,
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
) : AutoCloseable {
    private val appContext = context.applicationContext
    private val cm = appContext.getSystemService(ConnectivityManager::class.java)
    private var registered = false
    private var ownsScope = false

    constructor(context: Context, client: ConnectClient) : this(
        context = context,
        client = client,
        scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    ) {
        ownsScope = true
    }

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            syncActiveDns(cm?.getLinkProperties(network))
            scope.launch {
                runCatching { client.networkChanged() }
            }
        }

        override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
            syncActiveDns(linkProperties)
        }

        override fun onLost(network: Network) {
            syncCurrentActiveDns()
            scope.launch {
                runCatching { client.networkChanged() }
            }
        }
    }

    fun start(): ConnectNetworkObserver {
        syncCurrentActiveDns()
        if (!registered && cm != null) {
            val req = NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build()
            runCatching {
                cm.registerNetworkCallback(req, callback)
                registered = true
            }
        }
        return this
    }

    fun syncCurrentActiveDns() {
        val active = cm?.activeNetwork ?: return
        syncActiveDns(cm.getLinkProperties(active))
    }

    private fun syncActiveDns(props: LinkProperties?) {
        val ips = props?.dnsServers
            ?.mapNotNull { it.hostAddress?.substringBefore('%') }
            ?.filter { it.isNotBlank() }
            .orEmpty()
        if (ips.isNotEmpty()) {
            client.setDnsServers(ips)
        }
    }

    override fun close() {
        if (registered && cm != null) {
            runCatching { cm.unregisterNetworkCallback(callback) }
            registered = false
        }
        if (ownsScope) {
            scope.cancel()
        }
    }
}

object PalveniConnect {
    /**
     * Restores a [ConnectClient] using the identity, session, device ID and
     * certificates persisted in [keychain], and optionally Prime-syncs active
     * Android DNS servers when [context] is supplied.
     */
    fun restore(
        controlUrl: String,
        keychain: DeviceKeychain,
        alternateUrls: List<String> = emptyList(),
        context: Context? = null
    ): ConnectClient {
        val secret = keychain.deviceSecret()
        val client = if (alternateUrls.isEmpty()) {
            ConnectClient(controlUrl, secret)
        } else {
            ConnectClient.withAlternates(controlUrl, alternateUrls, secret)
        }
        client.setSession(keychain.sessionToken())
        client.setDeviceId(keychain.deviceId())
        val certs = keychain.certificates()
        if (certs.isNotEmpty()) {
            client.setCertificates(certs)
        }
        if (context != null) {
            val cm = context.applicationContext.getSystemService(ConnectivityManager::class.java)
            val dns = cm?.activeNetwork
                ?.let(cm::getLinkProperties)
                ?.dnsServers
                ?.mapNotNull { it.hostAddress?.substringBefore('%') }
                .orEmpty()
            if (dns.isNotEmpty()) {
                client.setDnsServers(dns)
            }
        }
        return client
    }
}

suspend fun ConnectClient.signIn(
    username: String,
    password: String,
    deviceName: String,
    keychain: DeviceKeychain,
    platform: String? = "android"
): ConnectSession {
    val session = login(username, password)
    keychain.setSessionToken(session.token)
    val device = registerDevice(deviceName, platform)
    keychain.setDeviceId(device.id)
    return session
}

suspend fun ConnectClient.signUp(
    username: String,
    password: String,
    deviceName: String,
    keychain: DeviceKeychain,
    inviteCode: String? = null,
    platform: String? = "android"
): ConnectSession {
    val session = signUp(username, password, inviteCode)
    keychain.setSessionToken(session.token)
    val device = registerDevice(deviceName, platform)
    keychain.setDeviceId(device.id)
    return session
}

suspend fun ConnectClient.signOut(keychain: DeviceKeychain) {
    runCatching { logout() }
    keychain.setSessionToken(null)
    keychain.setDeviceId(null)
}

suspend fun ConnectClient.deleteAccount(keychain: DeviceKeychain) {
    deleteAccount()
    keychain.setSessionToken(null)
    keychain.setDeviceId(null)
}

fun ConnectClient.certifyThisDevice(
    lockKey: ConnectLockKey,
    label: String,
    keychain: DeviceKeychain? = null
): String {
    val cert = signDeviceCertificate(
        lockSecret = lockKey.secret,
        devicePublicKey = devicePublicKey(),
        label = label,
        services = emptyList(),
        nodes = emptyList(),
        expiresAt = null
    )
    val merged = (keychain?.certificates().orEmpty() + cert).distinct()
    setCertificates(merged)
    keychain?.setCertificates(merged)
    return cert
}
