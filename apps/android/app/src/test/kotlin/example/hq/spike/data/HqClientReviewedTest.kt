package example.hq.spike.data

import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

class HqClientReviewedTest {
    private lateinit var server: ServerSocket
    private val requestLines = CopyOnWriteArrayList<String>()
    private val requestHeaders = CopyOnWriteArrayList<Map<String, String>>()
    private val requestBodies = CopyOnWriteArrayList<String>()
    private var answer: (String, String) -> Pair<Int, String> = { _, _ -> 200 to """{"reviewed":1}""" }

    @Before fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream().bufferedReader()
                        val line = input.readLine() ?: return@use
                        requestLines += line
                        val headers = mutableMapOf<String, String>()
                        var contentLength = 0
                        while (true) {
                            val header = input.readLine().orEmpty()
                            if (header.isEmpty()) break
                            val sep = header.indexOf(':')
                            if (sep > 0) {
                                val k = header.substring(0, sep).trim().lowercase()
                                val v = header.substring(sep + 1).trim()
                                headers[k] = v
                                if (k == "content-length") contentLength = v.toIntOrNull() ?: 0
                            }
                        }
                        requestHeaders += headers
                        val bodyChars = CharArray(contentLength)
                        var read = 0
                        while (read < contentLength) {
                            val n = input.read(bodyChars, read, contentLength - read)
                            if (n < 0) break
                            read += n
                        }
                        val reqBody = String(bodyChars, 0, read)
                        requestBodies += reqBody
                        val (code, body) = answer(line, reqBody)
                        val bytes = body.toByteArray()
                        socket.getOutputStream().apply {
                            write("HTTP/1.1 $code X\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(bytes)
                            flush()
                        }
                    }
                } catch (_: java.io.IOException) {
                    // Server closed at the end of the test.
                }
            }
        }.apply { isDaemon = true }.start()
    }

    @After fun stop() {
        AppLock.token = null
        server.close()
    }

    private fun client() = HqClient({ "t-owner" }, "http://127.0.0.1:${server.localPort}")

    @Test fun sendsClientHeaderUnlockHeaderAndThroughBody() = runBlocking {
        AppLock.token = "unlock-pin-token"
        answer = { _, _ -> 200 to """{"reviewed":2}""" }

        val count = client().markThreadReviewed("th-1", "msg-42")
        assertEquals(2, count)
        assertEquals("POST /api/chat/threads/th-1/reviewed HTTP/1.1", requestLines[0])
        assertEquals("android", requestHeaders[0]["x-hq-client"])
        assertEquals("unlock-pin-token", requestHeaders[0][AppLock.HEADER.lowercase()])
        assertEquals("msg-42", JSONObject(requestBodies[0]).getString("through"))
    }

    @Test fun throwsHqUnavailableWith409OnConflict() = runBlocking {
        answer = { _, _ -> 409 to """{"error":"the chat changed since you looked; nothing was marked"}""" }

        try {
            client().markThreadReviewed("th-1", "msg-old")
            fail("expected 409 HqUnavailable")
        } catch (e: HqUnavailable) {
            assertEquals(HqClient.HTTP_CONFLICT, e.status)
        }
    }
}
