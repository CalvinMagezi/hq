package example.hq.spike.data

import example.hq.spike.ui.inbox.inboxLists
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

class HqClientSecretsTest {
    private lateinit var server: ServerSocket
    private val requestLines = CopyOnWriteArrayList<String>()
    private val requestBodies = CopyOnWriteArrayList<String>()
    private var answer: (String) -> Pair<Int, String> = { 200 to "{}" }

    @Before fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream().bufferedReader()
                        val line = input.readLine() ?: return@use
                        requestLines += line
                        var contentLength = 0
                        while (true) {
                            val header = input.readLine().orEmpty()
                            if (header.isEmpty()) break
                            if (header.startsWith("Content-Length:", ignoreCase = true)) contentLength = header.substringAfter(':').trim().toIntOrNull() ?: 0
                        }
                        val chars = CharArray(contentLength)
                        var read = 0
                        while (read < contentLength) {
                            val n = input.read(chars, read, contentLength - read)
                            if (n < 0) break
                            read += n
                        }
                        requestBodies += String(chars, 0, read)
                        val (code, body) = answer(line)
                        val bytes = body.toByteArray()
                        socket.getOutputStream().apply {
                            write("HTTP/1.1 $code X\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(bytes)
                            flush()
                        }
                    }
                } catch (e: java.io.IOException) {
                    // Server closed at the end of the test.
                }
            }
        }.apply { isDaemon = true }.start()
    }

    @After fun stop() = server.close()

    private fun client() = HqClient({ "t-owner" }, "http://127.0.0.1:${server.localPort}")

    @Test fun readsPendingRequestsAsMetadataOnly() = runBlocking {
        answer = {
            200 to """{"requests":[{"request_id":"sr-1","thread_id":"t-9","host":"studio","target_kind":"repo_env","cwd":"/work/app","env_file":".env.local",
                "vars":[{"name":"API_KEY","label":"Stripe"},{"name":"HOOK","optional":true}],"reason":"Deploy needs it","created_at":"2026-12-17T10:00:00Z","expires_at":"2026-12-17T10:15:00Z"}]}"""
        }
        val all = client().pendingSecrets()
        assertEquals("GET /api/secrets/pending HTTP/1.1", requestLines[0])
        val r = all.single()
        assertEquals("sr-1", r.requestId)
        assertEquals("t-9", r.threadId)
        assertEquals("/work/app", r.cwd)
        assertEquals(listOf(SecretVar("API_KEY", "Stripe", false), SecretVar("HOOK", null, true)), r.vars)
        assertEquals("2026-12-17T10:15:00Z", r.expiresAt)
    }

    @Test fun anAbsentThreadIdIsNull() = runBlocking {
        answer = { 200 to """{"requests":[{"request_id":"sr-2","host":"h","target_kind":"repo_env","cwd":"/a","env_file":".env","vars":[],"reason":"","created_at":"","expires_at":""}]}""" }
        assertNull(client().pendingSecrets().single().threadId)
    }

    @Test fun fulfillPostsTheValuesOnceAndReadsTheReceipt() = runBlocking {
        answer = { 200 to """{"status":"delivered","request_id":"sr 1","vars_delivered":["API_KEY"],"target_summary":"studio:app/.env.local"}""" }
        val res = client().fulfillSecret("sr 1", mapOf("API_KEY" to "sk-test"))
        assertEquals("POST /api/secrets/fulfill/sr+1 HTTP/1.1", requestLines[0])
        assertEquals("sk-test", JSONObject(requestBodies[0]).getJSONObject("values").getString("API_KEY"))
        assertEquals(SecretResolution(SECRET_DELIVERED, "sr 1", listOf("API_KEY"), "studio:app/.env.local"), res)
    }

    @Test fun cancelPostsToTheCancelRoute() = runBlocking {
        answer = { 200 to """{"status":"cancelled","request_id":"sr-1","vars_delivered":[],"target_summary":"studio:app/.env.local"}""" }
        val res = client().cancelSecret("sr-1")
        assertEquals("POST /api/secrets/cancel/sr-1 HTTP/1.1", requestLines[0])
        assertEquals(SECRET_CANCELLED, res.status)
    }

    @Test fun aGoneRequestSurfacesItsStatusAndMessage() = runBlocking {
        answer = { 410 to """{"error":"secret request is no longer active (expired)"}""" }
        try {
            client().fulfillSecret("sr-1", mapOf("A" to "x"))
            fail("expected HqUnavailable")
        } catch (e: HqUnavailable) {
            assertEquals(410, e.status)
            assertEquals("secret request is no longer active (expired)", e.serverMessage)
        }
    }

    @Test fun theServersOwnPairedItemIsRecognisedAndDropped() = runBlocking {
        // The shape crates/hq-web/src/notifications_api.rs sends: the source lands in metadata.extra.source_task, and category is "value".
        fun item(id: String, source: String) = """{"id":"$id","kind":"action_needed","category":"value","title":"Secrets requested for studio:app/.env.local","description":"Deploy\n\nVariables: API_KEY",
            "state":"pending","created_at":"2026-12-17T10:00:00Z","metadata":{"score":0.5,"extra":{"source_task":"$source","val_kind":"action_needed"}},"actions":["approve","dismiss"],"topic":"x","silenced":false,"owner_only":true,"source_group":"owner"}"""
        answer = { 200 to """{"notifications":[${item("val_1", SECRET_REQUEST_SOURCE)},${item("val_2", "export-task")}],"unread_count":0,"pending_approvals_count":2}""" }
        val items = client().notifications("pending").items
        assertEquals(listOf(SECRET_REQUEST_SOURCE, "export-task"), items.map { it.sourceTask })
        assertEquals(listOf("val_2"), inboxLists(items, emptyList()).needs.map { it.id })
    }

    @Test fun thePlainInboxCardOfASecretRequestIsDropped() {
        fun item(id: String, source: String) = HqClient.InboxItem(id, "action_needed", "t", "b", "pending", "2026-12-17T10:00:00Z", null, source, null, listOf("approve", "dismiss"))
        val lists = inboxLists(listOf(item("v1", SECRET_REQUEST_SOURCE), item("v2", "export-task")), emptyList())
        assertEquals(listOf("v2"), lists.needs.map { it.id })
        assertTrue(lists.updates.isEmpty())
    }
}
