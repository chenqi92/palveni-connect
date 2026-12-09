package com.palveni.connect

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import javax.crypto.KeyGenerator

class ConnectSdkTest {
    @Test
    fun aesGcmEnvelopeRoundTripsAndRejectsTamperedAad() {
        val keyGen = KeyGenerator.getInstance("AES").apply { init(256) }
        val envelope = AesGcmEnvelope(keyGen.generateKey())
        val payload = "palveni-session-token-123".toByteArray(Charsets.UTF_8)
        val aad = "com.palveni.connect:session-token".toByteArray(Charsets.UTF_8)

        val sealed = envelope.seal(payload, aad)
        assertArrayEquals(payload, envelope.open(sealed, aad))

        assertThrows(Exception::class.java) {
            envelope.open(sealed, "wrong-aad".toByteArray(Charsets.UTF_8))
        }
    }

    @Test
    fun deviceKeychainCreatesSecretOnceAndPersistsSessionAndCertificates() {
        val fixedSecret = ByteArray(32) { idx -> (idx + 7).toByte() }
        var generatedCount = 0
        val keychain = DeviceKeychain(InMemoryVault()) {
            generatedCount += 1
            fixedSecret
        }

        assertArrayEquals(fixedSecret, keychain.deviceSecret())
        assertArrayEquals(fixedSecret, keychain.deviceSecret())
        assertEquals(1, generatedCount)

        assertNull(keychain.sessionToken())
        keychain.setSessionToken("tok_abc")
        keychain.setDeviceId("dev_01")
        keychain.setCertificates(listOf("cert-1", "cert-2"))

        assertEquals("tok_abc", keychain.sessionToken())
        assertEquals("dev_01", keychain.deviceId())
        assertEquals(listOf("cert-1", "cert-2"), keychain.certificates())

        keychain.setSessionToken(null)
        keychain.setCertificates(emptyList())
        assertNull(keychain.sessionToken())
        assertEquals(emptyList<String>(), keychain.certificates())
    }
}
