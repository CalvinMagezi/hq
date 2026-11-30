package example.hq.spike.capture

import example.hq.spike.data.HqUnavailable
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlin.random.Random
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private class Kill : RuntimeException("kill")

class SentLogTest {
    private fun item(id: String, title: String = id) = Queued(id, Queued.KIND_NOTE, title, JSONObject().put("folder", "f").put("title", title), 1L)
    private fun dir() = java.nio.file.Files.createTempDirectory("sentlog").toFile()

    @Test fun recordingTheSameIdTwiceKeepsOneEntry() {
        val d = dir()
        val log = SentLog(File(d, "sent.json"))
        log.record(item("a"), "p/a.md", 1L)
        log.record(item("a"), "p/other.md", 2L)
        assertEquals(listOf("a"), log.all().map { it.id })
        assertEquals("p/a.md", log.all().single().ref)
        assertEquals(1L, log.all().single().sentAt)
        d.deleteRecursively()
    }

    @Test fun theLogKeepsTheLastHundredAndCutsLongTitles() {
        val d = dir()
        val log = SentLog(File(d, "sent.json"))
        repeat(SentLog.MAX_ENTRIES + 5) { log.record(item("i$it", "x".repeat(200)), null) }
        val all = log.all()
        assertEquals(SentLog.MAX_ENTRIES, all.size)
        assertEquals("i5", all.first().id)
        assertEquals(SentLog.MAX_TITLE, all.first().title.length)
        d.deleteRecursively()
    }

    @Test fun aLogThatCannotBeReadIsKeptAsItIsNotWrittenOver() {
        val d = dir()
        val f = File(d, "sent.json").also { it.writeText("{ half") }
        val log = SentLog(f)
        log.record(item("n"), null)
        assertEquals(listOf("n"), log.all().map { it.id })
        assertEquals("{ half", File(f.path + ".bad").readText())
        d.deleteRecursively()
    }

    private fun hq(codes: List<Int>): Pair<java.net.ServerSocket, example.hq.spike.data.HqClient> {
        val answers = java.util.concurrent.atomic.AtomicInteger()
        val server = java.net.ServerSocket(0, 50, java.net.InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream().bufferedReader()
                        input.readLine() ?: return@use
                        var length = 0
                        while (true) {
                            val h = input.readLine().orEmpty()
                            if (h.isEmpty()) break
                            if (h.startsWith("Content-Length:", ignoreCase = true)) length = h.substringAfter(':').trim().toInt()
                        }
                        val buf = CharArray(length)
                        var read = 0
                        while (read < length) { val n = input.read(buf, read, length - read); if (n < 0) break; read += n }
                        val code = codes[minOf(answers.getAndIncrement(), codes.size - 1)]
                        val body = (if (code == 200) """{"success":true,"path":"p/a.md"}""" else "{}").toByteArray()
                        socket.getOutputStream().apply {
                            write("HTTP/1.1 $code X\r\nContent-Type: application/json\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(body)
                            flush()
                        }
                    }
                } catch (_: java.io.IOException) {}
            }
        }.start()
        return server to example.hq.spike.data.HqClient({ "t" }, "http://127.0.0.1:${server.localPort}")
    }

    @Test fun a409IsRetriedNotRefused() {
        val d = dir()
        val box = Outbox(File(d, "outbox.json"))
        val log = SentLog(File(d, "sent.json"))
        box.add(item("a"))
        val (server, client) = hq(listOf(409, 200))
        try {
            assertEquals(0, runBlocking { OutboxSender.flush(client, box, log) })
            assertEquals(null, box.all().single().failure)
            assertEquals(1, runBlocking { OutboxSender.flush(client, box, log) })
            assertTrue(box.all().isEmpty())
            assertEquals("p/a.md", log.all().single().ref)
        } finally { server.close(); d.deleteRecursively() }
    }

    @Test fun a400IsNotAcceptedAndStaysOutOfTheSentLog() {
        val d = dir()
        val box = Outbox(File(d, "outbox.json"))
        val log = SentLog(File(d, "sent.json"))
        box.add(item("a"))
        val (server, client) = hq(listOf(400))
        try {
            runBlocking { OutboxSender.flush(client, box, log) }
            assertEquals("HQ did not accept it", box.all().single().failure)
            assertTrue(log.all().isEmpty())
        } finally { server.close(); d.deleteRecursively() }
    }

    @Test fun aStopBetweenLogAndRemoveResendsOnceAndLogsOnce() {
        val d = dir()
        var armed = true
        val box = Outbox(File(d, "outbox.json")) { if (it == "remove" && armed) { armed = false; throw Kill() } }
        val log = SentLog(File(d, "sent.json"))
        box.add(item("a"))
        val server = ConcurrentHashMap<String, Int>()
        val send: suspend (Queued) -> Sent = { server.putIfAbsent(it.id, 1); Sent.Done("p/${it.id}") }
        try { runBlocking { OutboxSender.flush(box, log, send) } } catch (_: Kill) {}
        assertEquals(1, Outbox(File(d, "outbox.json")).all().size)
        runBlocking { OutboxSender.flush(Outbox(File(d, "outbox.json")), SentLog(File(d, "sent.json")), send) }
        assertTrue(Outbox(File(d, "outbox.json")).all().isEmpty())
        assertEquals(1, SentLog(File(d, "sent.json")).all().size)
        assertEquals(1, server["a"])
        d.deleteRecursively()
    }

    @Test fun aThousandItemsStoppedAtRandomPointsAreStoredOnceAndLeaveTheBox() {
        val seed = 20260101L
        val rnd = Random(seed)
        val d = dir()
        val boxFile = File(d, "outbox.json")
        val logFile = File(d, "sent.json")
        val server = ConcurrentHashMap<String, Int>()
        var point: String? = null
        fun maybe(p: String) { if (point == p) { point = null; throw Kill() } }
        fun pick() { point = if (rnd.nextDouble() < 0.3) listOf("before", "stored", "record", "remove", "outbox-move", "sent-move").random(rnd) else null }
        fun boxNew() = Outbox(boxFile) { maybe(it) }
        fun logNew() = SentLog(logFile) { maybe(if (it == "record") "record" else it) }
        val ids = (0 until 1000).map { "id-$it" }
        run { val b = Outbox(boxFile); ids.forEach { b.add(item(it)) } }
        var restarts = 0
        var guard = 0
        while (Outbox(boxFile).all().isNotEmpty()) {
            check(guard++ < 20000) { "no progress, seed $seed" }
            pick()
            val box = boxNew()
            val log = logNew()
            try {
                runBlocking {
                    OutboxSender.flush(box, log) {
                        maybe("before")
                        server.putIfAbsent(it.id, 1)
                        maybe("stored")
                        Sent.Done("p/${it.id}")
                    }
                }
            } catch (_: Kill) { restarts++ }
            point = null
        }
        assertTrue("some stops happened, seed $seed", restarts > 0)
        assertEquals("seed $seed", 1000, server.size)
        assertTrue("seed $seed", ids.all { server.containsKey(it) })
        assertTrue(Outbox(boxFile).all().isEmpty())
        val last = SentLog(logFile).all().map { it.id }
        assertEquals(last.size, last.toSet().size)
        assertEquals(SentLog.MAX_ENTRIES, last.size)
        assertTrue(last.all { server.containsKey(it) })
        assertFalse(File(boxFile.path + ".bad").exists() || File(logFile.path + ".bad").exists())
        d.deleteRecursively()
    }

    @Test fun aFailingLogWriteDoesNotBlockDeliveryOrRepeatTheItem() {
        val d = dir()
        val box = Outbox(File(d, "outbox.json"))
        val log = SentLog(File(d, "sent.json")) { if (it == "sent-move") throw java.io.IOException("disk full") }
        box.add(item("a")); box.add(item("b"))
        var sends = 0
        val n = runBlocking { OutboxSender.flush(box, log) { sends++; Sent.Done(null) } }
        assertEquals(2, n)
        assertEquals(2, sends)
        assertTrue(box.all().isEmpty())
        d.deleteRecursively()
    }

    @Test fun aMalformedEntryIsSkippedAndTheRestOfTheLogKept() {
        val d = dir()
        val f = File(d, "sent.json").also { it.writeText("""{"items":[{"id":"a","kind":"note","sent_at":1},{"kind":"note"},{"id":"c","kind":"task","sent_at":3}]}""") }
        assertEquals(listOf("a", "c"), SentLog(f).all().map { it.id })
        assertFalse(File(f.path + ".bad").exists())
        d.deleteRecursively()
    }

    @Test fun aCutTitleNeverSplitsASurrogatePair() {
        val title = "x".repeat(SentLog.MAX_TITLE - 1) + "\uD83D\uDE00"
        val cut = SentLog.cut(title)
        assertEquals("x".repeat(SentLog.MAX_TITLE - 1), cut)
    }

    @Test fun aReadErrorIsNotFollowedByAnOverwrite() {
        val d = dir()
        val f = File(d, "outbox.json")
        val box = Outbox(f)
        box.add(item("a"))
        val before = f.readText()
        // Deleting read permission is how a non-missing read error is made; skipped where it has no effect (root).
        org.junit.Assume.assumeTrue(f.setReadable(false) && !f.canRead())
        try {
            assertTrue(box.all().isEmpty())
            var threw = false
            try { box.add(item("b")) } catch (_: java.io.IOException) { threw = true }
            assertTrue(threw)
        } finally { f.setReadable(true) }
        assertEquals(before, f.readText())
        d.deleteRecursively()
    }

    @Test fun clearForgetsEverySend() {
        val d = dir()
        val log = SentLog(File(d, "sent.json"))
        log.record(item("a"), null)
        log.clear()
        assertTrue(log.all().isEmpty())
        d.deleteRecursively()
    }
}
