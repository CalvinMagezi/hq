package example.hq.spike.share

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.HqClient
import java.io.DataInputStream
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test

/** A share sent to another device's HQ, against a stand-in on loopback: the ticket, the socket, the frame and HQ's answer to it. */
class FollowedShareTest {
    private lateinit var server: ServerSocket
    private val frames = CopyOnWriteArrayList<String>()
    private var answers: List<String> = emptyList()

    @Before fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    val socket = server.accept()
                    Thread { runCatching { socket.use(::serve) } }.apply { isDaemon = true }.start()
                } catch (e: java.io.IOException) {
                    // The test finished and closed the socket.
                }
            }
        }.apply { isDaemon = true }.start()
    }

    @After fun stop() = server.close()

    private fun line(input: InputStream): String {
        val out = StringBuilder()
        while (true) {
            val b = input.read()
            if (b < 0 || b == '\n'.code) return out.toString().trimEnd('\r')
            out.append(b.toChar())
        }
    }

    /** One connection: the ticket request, or the chat socket, which reads one frame and sends [answers]. */
    private fun serve(socket: Socket) {
        val input = DataInputStream(socket.getInputStream())
        val out = socket.getOutputStream()
        val first = line(input)
        var key = ""
        while (true) {
            val header = line(input)
            if (header.isEmpty()) break
            if (header.startsWith("Sec-WebSocket-Key:", ignoreCase = true)) key = header.substringAfter(':').trim()
        }
        if (!first.startsWith("GET /ws")) {
            val body = """{"ticket":"one"}""".toByteArray()
            out.write("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray())
            out.write(body)
            out.flush()
            return
        }
        val accept = Base64.getEncoder().encodeToString(MessageDigest.getInstance("SHA-1").digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").toByteArray()))
        out.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: $accept\r\n\r\n".toByteArray())
        out.flush()
        frames += readText(input)
        for (answer in answers) {
            val bytes = answer.toByteArray()
            require(bytes.size < 126)
            out.write(byteArrayOf(0x81.toByte(), bytes.size.toByte()))
            out.write(bytes)
        }
        out.flush()
        input.read()
    }

    /** One masked text frame, as a client sends it. */
    private fun readText(input: DataInputStream): String {
        input.readByte()
        var length = input.readByte().toInt() and 0x7f
        if (length == 126) length = input.readUnsignedShort()
        val mask = ByteArray(4).also { input.readFully(it) }
        val data = ByteArray(length).also { input.readFully(it) }
        return String(ByteArray(length) { (data[it].toInt() xor mask[it % 4].toInt()).toByte() })
    }

    private fun send(clientId: String, waitMs: Long = 5_000) = runBlocking {
        val client = HqClient({ "t-one" }, "http://127.0.0.1:${server.localPort}")
        FollowedShare.send(client, JSONObject().put("type", "chat").put("client_id", clientId), clientId, waitMs)
    }

    @Test fun `it is delivered once that HQ starts on this message, not on another`() {
        answers = listOf("""{"type":"turn_start","client_id":"other"}""", """{"type":"turn_start","client_id":"c1"}""")
        assertEquals(FollowedShare.Sent.Delivered, send("c1"))
        assertEquals("c1", JSONObject(frames.single()).getString("client_id"))
    }

    @Test fun `a refusal says why, and a running reply is told apart`() {
        answers = listOf("""{"type":"chat_rejected","client_id":"c1","reason":"Locked","running":false}""")
        assertEquals(FollowedShare.Sent.Refused("Locked"), send("c1"))
        answers = listOf("""{"type":"chat_rejected","client_id":"c1","reason":"Busy","running":true}""")
        assertEquals(FollowedShare.Sent.Busy, send("c1"))
    }

    @Test fun `no answer is not taken for delivered`() {
        assertEquals(FollowedShare.Sent.Unreachable, send("c1", waitMs = 500))
        server.close()
        assertEquals(FollowedShare.Sent.Unreachable, send("c2"))
    }

    @Test fun `a repeat HQ already has counts as delivered`() {
        assertEquals(FollowedShare.Sent.Delivered, FollowedShare.outcome(ChatEvent.Duplicate("c1", null, "m1"), "c1"))
        assertNull(FollowedShare.outcome(ChatEvent.Duplicate("c2", null, "m1"), "c1"))
    }
}
