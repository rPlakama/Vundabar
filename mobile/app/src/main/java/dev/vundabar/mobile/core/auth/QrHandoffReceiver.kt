package dev.vundabar.mobile.core.auth

import dev.vundabar.mobile.core.network.dto.DirectHandoffPayload
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.BufferedInputStream
import java.io.Closeable
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Ephemeral, single-shot LAN/Tailscale HTTP receiver for zero-URL QR sign-in.
 *
 * Lets a fresh Android TV / device display a QR code *before* the user types a
 * server URL. When the already-signed-in phone approves, it mints a fresh
 * revocable API key and POSTs [DirectHandoffPayload] directly to `/handoff`.
 * The socket verifies the random one-time token in constant time, closes
 * immediately after one valid delivery, and never logs secret material.
 */
class QrHandoffReceiver : Closeable {
    private var serverSocket: ServerSocket? = null

    /** Local RFC1918 / Tailscale IPv4 address preferred for QR advertisement. */
    val localIp: String? = findLanOrTailscaleIpv4()

    val token: String = generateToken()

    val port: Int
        get() = serverSocket?.localPort ?: 0

    fun bind(): Boolean {
        if (localIp == null) return false
        return runCatching {
            val socket = ServerSocket()
            socket.reuseAddress = true
            socket.bind(InetSocketAddress(0))
            socket.soTimeout = ACCEPT_TIMEOUT_MS
            serverSocket = socket
            true
        }.getOrDefault(false)
    }

    /** Block on [Dispatchers.IO] until one valid handoff POST arrives or socket closes/times out. */
    suspend fun awaitPayload(): DirectHandoffPayload? = withContext(Dispatchers.IO) {
        val server = serverSocket ?: return@withContext null
        try {
            while (!server.isClosed) {
                val client = try {
                    server.accept()
                } catch (_: SocketException) {
                    return@withContext null
                }
                val parsed = handleClient(client)
                if (parsed != null) {
                    close()
                    return@withContext parsed
                }
            }
            null
        } catch (_: Exception) {
            null
        } finally {
            close()
        }
    }

    private fun handleClient(socket: Socket): DirectHandoffPayload? {
        socket.use { client ->
            client.soTimeout = CLIENT_TIMEOUT_MS
            val input = BufferedInputStream(client.getInputStream())
            val out = client.getOutputStream()

            val headerBytes = readUntilHeaderEnd(input) ?: return writeJson(out, 400, """{"ok":false}""").let { null }
            val headerText = String(headerBytes, Charsets.ISO_8859_1)
            val lines = headerText.split("\r\n")
            val requestLine = lines.firstOrNull().orEmpty()
            if (!requestLine.startsWith("POST /handoff ")) {
                writeJson(out, 404, """{"ok":false}""")
                return null
            }

            val contentLength = lines.drop(1)
                .firstOrNull { it.startsWith("Content-Length:", ignoreCase = true) }
                ?.substringAfter(':')
                ?.trim()
                ?.toIntOrNull()
                ?: 0
            if (contentLength <= 0 || contentLength > MAX_BODY_BYTES) {
                writeJson(out, 413, """{"ok":false}""")
                return null
            }

            val body = ByteArray(contentLength)
            var offset = 0
            while (offset < contentLength) {
                val read = input.read(body, offset, contentLength - offset)
                if (read < 0) break
                offset += read
            }
            if (offset != contentLength) {
                writeJson(out, 400, """{"ok":false}""")
                return null
            }

            val payload = runCatching {
                VundabarJson.decodeFromString(DirectHandoffPayload.serializer(), String(body, Charsets.UTF_8))
            }.getOrNull()
            if (payload == null || !constantTimeEquals(payload.token, token) || payload.apiKey.isBlank() || payload.mainUrl.isBlank()) {
                writeJson(out, 401, """{"ok":false}""")
                return null
            }
            writeJson(out, 200, """{"ok":true}""")
            return payload
        }
    }

    override fun close() {
        runCatching { serverSocket?.close() }
        serverSocket = null
    }

    private fun readUntilHeaderEnd(input: BufferedInputStream): ByteArray? {
        val buf = java.io.ByteArrayOutputStream(512)
        var state = 0
        while (buf.size() < MAX_HEADER_BYTES) {
            val b = input.read()
            if (b < 0) return null
            buf.write(b)
            state = when {
                state == 0 && b == '\r'.code -> 1
                state == 1 && b == '\n'.code -> 2
                state == 2 && b == '\r'.code -> 3
                state == 3 && b == '\n'.code -> return buf.toByteArray()
                b == '\r'.code -> 1
                else -> 0
            }
        }
        return null
    }

    private fun writeJson(out: java.io.OutputStream, status: Int, body: String) {
        val phrase = if (status == 200) "OK" else "Error"
        val bytes = body.toByteArray(Charsets.UTF_8)
        val headers = "HTTP/1.1 $status $phrase\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
        runCatching {
            out.write(headers.toByteArray(Charsets.US_ASCII))
            out.write(bytes)
            out.flush()
        }
    }

    private fun constantTimeEquals(a: String, b: String): Boolean =
        MessageDigest.isEqual(a.toByteArray(Charsets.UTF_8), b.toByteArray(Charsets.UTF_8))

    private fun generateToken(): String {
        val bytes = ByteArray(24)
        SecureRandom().nextBytes(bytes)
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }

    companion object {
        private const val ACCEPT_TIMEOUT_MS = 300_000
        private const val CLIENT_TIMEOUT_MS = 5_000
        private const val MAX_HEADER_BYTES = 8 * 1024
        private const val MAX_BODY_BYTES = 16 * 1024

        /** Prefer private LAN IPv4 (192.168/10/172.16–31), then Tailscale CGNAT (100.64/10). */
        fun findLanOrTailscaleIpv4(): String? {
            val candidates = mutableListOf<String>()
            runCatching {
                val interfaces = NetworkInterface.getNetworkInterfaces() ?: return null
                for (iface in interfaces) {
                    if (!iface.isUp || iface.isLoopback) continue
                    for (addr in iface.inetAddresses) {
                        if (addr !is Inet4Address || addr.isLoopbackAddress) continue
                        val ip = addr.hostAddress ?: continue
                        if (QrPairingCodec.isPrivateOrTailscaleIp(ip)) {
                            candidates += ip
                        }
                    }
                }
            }
            return candidates.firstOrNull { !it.startsWith("100.") } ?: candidates.firstOrNull()
        }
    }
}
