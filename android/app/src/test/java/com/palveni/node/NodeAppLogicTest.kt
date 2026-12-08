package com.palveni.node

import com.palveni.node.data.NodeAppConfig
import com.palveni.node.data.NodeRepository
import com.palveni.node.data.ServerMode
import com.palveni.node.service.KeepAliveDiagnostics
import com.palveni.node.service.OemFamily
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NodeAppLogicTest {
    @Test
    fun configSelectsDefaultOrCustomControlServerAndKey() {
        val defaultUrl = "https://connect.palveni.com"
        val defaultKey = "80056095987ae92843531e29264996cd3f56d1da405c3369e61942b98930e87e"

        val def = NodeAppConfig(serverMode = ServerMode.DEFAULT)
        assertEquals(defaultUrl, def.effectiveControlUrl(defaultUrl))
        assertEquals(defaultKey, def.effectiveServerKey(defaultKey))
        assertEquals(false, def.vpnKeepAliveEnabled)

        val customNoKey = NodeAppConfig(
            serverMode = ServerMode.CUSTOM,
            customControlUrl = "https://my.home.example.com/",
            customServerKey = "   ",
            bindIpsRaw = "192.168.1.50, 2408:8000::10"
        )
        assertEquals("https://my.home.example.com", customNoKey.effectiveControlUrl(defaultUrl))
        assertNull(customNoKey.effectiveServerKey(defaultKey))
        assertEquals(listOf("192.168.1.50", "2408:8000::10"), customNoKey.parsedBindIps())
    }

    @Test
    fun detectsMajorOemFamiliesForKeepAliveGuidance() {
        assertEquals(OemFamily.XIAOMI, KeepAliveDiagnostics.detectOem("Xiaomi", "Redmi"))
        assertEquals(OemFamily.HUAWEI, KeepAliveDiagnostics.detectOem("HUAWEI", "HUAWEI"))
        assertEquals(OemFamily.HONOR, KeepAliveDiagnostics.detectOem("HONOR", "HONOR"))
        assertEquals(OemFamily.OPPO, KeepAliveDiagnostics.detectOem("OnePlus", "OnePlus"))
        assertEquals(OemFamily.VIVO, KeepAliveDiagnostics.detectOem("vivo", "iQOO"))
        assertEquals(OemFamily.SAMSUNG, KeepAliveDiagnostics.detectOem("samsung", "samsung"))
        assertEquals(OemFamily.GENERIC, KeepAliveDiagnostics.detectOem("Google", "Pixel"))
    }

    @Test
    fun extractsIpv4SubnetPrefixSafely() {
        assertEquals("192.168.31.", NodeRepository.extractIpv4SubnetPrefix("192.168.31.42"))
        assertEquals("10.0.0.", NodeRepository.extractIpv4SubnetPrefix("10.0.0.9"))
        assertNull(NodeRepository.extractIpv4SubnetPrefix("127.0.0.1"))
        assertNull(NodeRepository.extractIpv4SubnetPrefix("not-an-ip"))
        assertNull(NodeRepository.extractIpv4SubnetPrefix(null))
    }
}
