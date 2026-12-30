package dev.vundabar.mobile.core.auth

import dev.vundabar.mobile.core.network.dto.QrClientKind
import dev.vundabar.mobile.core.network.dto.QrStartRequest
import dev.vundabar.mobile.core.network.dto.VundabarJson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QrPairingTest {

    @Test
    fun buildAndParseRoundTripWithServerAndPairId() {
        val uri = QrPairingCodec.buildUri(
            serverUrl = "https://media.example.com/vundabar/",
            pairId = "pair_123-abc",
            userCode = "ab-c 7d9",
        )
        assertTrue(uri.startsWith("vundabar-qr://pair?v=1&"))
        assertTrue(uri.contains("id=pair_123-abc"))
        assertTrue(uri.contains("code=ABC7D9"))

        val parsed = QrPairingCodec.parse(uri)
        assertNotNull(parsed)
        assertEquals("https://media.example.com/vundabar", parsed?.serverUrl)
        assertEquals("pair_123-abc", parsed?.pairId)
        assertEquals("ABC7D9", parsed?.userCode)
    }

    @Test
    fun parseNormalizesPlainSixCharCode() {
        val parsed = QrPairingCodec.parse("  ab-c 123 ")
        assertNotNull(parsed)
        assertNull(parsed?.serverUrl)
        assertNull(parsed?.pairId)
        assertEquals("ABC123", parsed?.userCode)
    }

    @Test
    fun parseSupportsUriWithoutServerOrPairId() {
        val parsed = QrPairingCodec.parse("vundabar-qr://pair?v=1&code=k9m-2pq")
        assertNotNull(parsed)
        assertNull(parsed?.serverUrl)
        assertNull(parsed?.pairId)
        assertEquals("K9M2PQ", parsed?.userCode)
    }

    @Test
    fun parseRejectsInvalidInputs() {
        assertNull(QrPairingCodec.parse(""))
        assertNull(QrPairingCodec.parse("   "))
        assertNull(QrPairingCodec.parse("ABC12"))
        assertNull(QrPairingCodec.parse("ABC1234"))
        assertNull(QrPairingCodec.parse("ABC_12"))
        assertNull(QrPairingCodec.parse("https://media.example.com/pair?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://other?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair/extra?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=2&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1&code=BAD!@#"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1&server=ftp://bad.host&code=ABC123"))
    }

    @Test
    fun formatCodeDisplayInsertsSpaceInMiddle() {
        assertEquals("ABC DEF", QrPairingCodec.formatCodeDisplay("ABCDEF"))
        assertEquals("ABC 7D9", QrPairingCodec.formatCodeDisplay("ab-c 7d9"))
        assertEquals("AB12", QrPairingCodec.formatCodeDisplay("ab-12"))
    }

    @Test
    fun isSameServerOriginMatchesMainOrSecondary() {
        val creds = ServerCredentials(
            baseUrl = "http://192.168.1.10:8097",
            secondaryBaseUrl = "https://media.example.com",
        )
        assertTrue(QrPairingCodec.isSameServerOrigin("http://192.168.1.10:8097/", creds))
        assertTrue(QrPairingCodec.isSameServerOrigin("https://media.example.com/", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("https://other.example.com", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("http://192.168.1.10:8098", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("not a url", creds))
    }

    @Test
    fun qrStartRequestAlwaysSerializesClientKindExplicitly() {
        val json = VundabarJson.encodeToString(
            QrStartRequest.serializer(),
            QrStartRequest(clientKind = QrClientKind.Native, deviceLabel = "TCL Smart TV"),
        )
        assertTrue("expected client_kind in $json", json.contains("\"client_kind\":\"native\""))
        assertTrue("expected device_label in $json", json.contains("\"device_label\":\"TCL Smart TV\""))
    }

    @Test
    fun handoffUriRoundTripsAndRejectsPublicIps() {
        val uri = QrPairingCodec.buildHandoffUri(
            host = "192.168.1.50",
            port = 43210,
            token = "abcdefghijklmnopqrstuvwx",
            deviceLabel = "TCL Smart TV",
        )
        val parsed = QrPairingCodec.parseHandoff(uri)
        assertNotNull(parsed)
        assertEquals("192.168.1.50", parsed?.host)
        assertEquals(43210, parsed?.port)
        assertEquals("abcdefghijklmnopqrstuvwx", parsed?.token)
        assertEquals("TCL Smart TV", parsed?.deviceLabel)

        assertTrue(QrPairingCodec.isPrivateOrTailscaleIp("10.0.0.5"))
        assertTrue(QrPairingCodec.isPrivateOrTailscaleIp("172.20.1.2"))
        assertTrue(QrPairingCodec.isPrivateOrTailscaleIp("192.168.1.1"))
        assertTrue(QrPairingCodec.isPrivateOrTailscaleIp("100.88.4.12"))
        assertFalse(QrPairingCodec.isPrivateOrTailscaleIp("8.8.8.8"))
        assertFalse(QrPairingCodec.isPrivateOrTailscaleIp("1.1.1.1"))
        assertFalse(QrPairingCodec.isPrivateOrTailscaleIp("evil.example.com"))
        assertNull(
            QrPairingCodec.parseHandoff(
                QrPairingCodec.buildHandoffUri("8.8.8.8", 43210, "abcdefghijklmnopqrstuvwx", "Bad"),
            ),
        )
    }
}
