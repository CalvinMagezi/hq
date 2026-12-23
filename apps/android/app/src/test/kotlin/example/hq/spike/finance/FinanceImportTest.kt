package example.hq.spike.finance

import example.hq.spike.data.ChatEvent
import example.hq.spike.deviceactions.DeviceActionHandler
import example.hq.spike.deviceactions.DeviceActionLink
import example.hq.spike.deviceactions.DeviceActionModule
import example.hq.spike.deviceactions.DeviceActionRegistry
import example.hq.spike.deviceactions.DeviceOutcome
import java.time.Instant
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Assert.fail
import org.junit.Test

class FinanceImportTest {
    private val requestId = "3f2b8a52-6f0e-4d3e-9a55-0d0c3c1f7a99"
    private val nowMs = 1_700_000_000_000L

    private class FakePrefs(
        var enabled: Boolean = true,
        var markMs: Long? = null,
    ) : FinancePrefsStore {
        var automatic = false
        override fun isAutoImportEnabled() = automatic
        val seenRequests = mutableSetOf<String>()
        var lastCounts: FinanceCounts? = null
        var lastRecordedMark: Long? = null
        var recordCalls = 0

        override fun isEnabled() = enabled
        override fun lastMarkMs() = markMs
        override fun recordImport(markMs: Long?, importedAtMs: Long, counts: FinanceCounts) {
            recordCalls++
            lastCounts = counts
            if (markMs != null && (this.markMs == null || markMs > this.markMs!!)) {
                this.markMs = markMs
            }
            lastRecordedMark = markMs
        }
        override fun hasRequestId(requestId: String) = requestId in seenRequests
        override fun rememberRequestId(requestId: String) { seenRequests += requestId }
    }

    private class FakeReader(
        var allowed: Boolean = true,
        var messages: List<FinanceMessage> = emptyList(),
        var fail: Boolean = false,
    ) : SmsInbox {
        var readCalls = 0
        var scannedRows = 0
        var onRead: () -> Unit = {}
        var lastSenders: List<String> = emptyList()
        var lastSinceMs: Long = -1L
        var lastMax: Int = -1

        override fun hasPermission() = allowed
        override fun <T> scan(senders: List<String>, sinceMs: Long, consume: (Sequence<FinanceMessage>) -> T): T =
            consume(read(senders, sinceMs, Int.MAX_VALUE).sortedByDescending { it.dateMs }
                .asSequence().onEach { scannedRows++ })

        override fun read(senders: List<String>, sinceMs: Long, maxMessages: Int): List<FinanceMessage> {
            readCalls++
            lastSenders = senders
            lastSinceMs = sinceMs
            lastMax = maxMessages
            if (fail) throw FinanceReadException(FinanceLimits.REASON_SMS_READ_FAILED)
            onRead()
            return messages
        }
    }

    private class FakePoster(
        var fail: Boolean = false,
        var counts: FinanceCounts = FinanceCounts(seen = 2, ignored = 0, transactions = 2, added = 1, waitingForReview = 1),
    ) : FinancePoster {
        var postCalls = 0
        var lastActionId: String? = null
        var lastPayload: JSONObject? = null

        override fun postImport(actionId: String, payload: JSONObject): FinanceCounts {
            postCalls++
            lastActionId = actionId
            lastPayload = payload
            if (fail) throw FinanceUploadException(FinanceLimits.REASON_UPLOAD_FAILED)
            return counts
        }
    }

    private fun validPayload(
        senders: List<String> = FinanceLimits.ALLOWED_SENDERS,
        maxMessages: Int = 2000,
        sinceDays: Any? = null,
    ): JSONObject = JSONObject()
        .put("request_id", requestId)
        .put("senders", JSONArray(senders))
        .put("max_messages", maxMessages)
        .also { if (sinceDays != null) it.put("since_days", sinceDays) }

    private fun validRequest(
        id: String = requestId,
        senders: List<String> = FinanceLimits.ALLOWED_SENDERS,
        maxMessages: Int = 2000,
        sinceDays: Int? = null,
    ) = FinanceImportRequest(id, senders, maxMessages, sinceDays)

    @Test fun rejectsUnknownField() {
        val p = validPayload().put("extra", "nope")
        val res = FinanceRequests.parse(p) as ParsedFinanceRequest.Bad
        assertEquals("invalid_request", res.outcome.code)
        assertEquals(FinanceLimits.REASON_UNKNOWN_FIELD, res.outcome.reason)
    }

    @Test fun rejectsBadSinceDays() {
        for (bad in listOf<Any>(0, -1, 366, "14", true, 14.5)) {
            val res = FinanceRequests.parse(validPayload(sinceDays = bad))
            assertTrue("expected Bad for $bad", res is ParsedFinanceRequest.Bad)
            assertEquals(FinanceLimits.REASON_INVALID_SINCE_DAYS, (res as ParsedFinanceRequest.Bad).outcome.reason)
        }
        val ok = FinanceRequests.parse(validPayload(sinceDays = 14)) as ParsedFinanceRequest.Ok
        assertEquals(14, ok.request.sinceDays)
        val absent = FinanceRequests.parse(validPayload()) as ParsedFinanceRequest.Ok
        assertNull(absent.request.sinceDays)
    }

    @Test fun rejectsDisallowedOrEmptySenders() {
        val badLists = listOf(
            emptyList(),
            listOf("BankOTP"),
            listOf("MTNMobMoney", "UnknownSender"),
            listOf(" "),
        )
        for (senders in badLists) {
            val res = FinanceRequests.parse(validPayload(senders = senders))
            assertTrue("expected Bad for $senders", res is ParsedFinanceRequest.Bad)
            assertEquals(FinanceLimits.REASON_INVALID_SENDERS, (res as ParsedFinanceRequest.Bad).outcome.reason)
        }
        val mixedCase = FinanceRequests.parse(validPayload(senders = listOf("mtnmobmoney", "AirtelMoney")))
        assertTrue(mixedCase is ParsedFinanceRequest.Ok)
    }

    @Test fun rejectsMaxMessagesOverLimitOrNonPositive() {
        for (bad in listOf(0, -5, 2001, 10000)) {
            val res = FinanceRequests.parse(validPayload(maxMessages = bad))
            assertTrue("expected Bad for $bad", res is ParsedFinanceRequest.Bad)
            assertEquals(FinanceLimits.REASON_INVALID_MAX_MESSAGES, (res as ParsedFinanceRequest.Bad).outcome.reason)
        }
        val ok = FinanceRequests.parse(validPayload(maxMessages = 2000))
        assertTrue(ok is ParsedFinanceRequest.Ok)
    }

    @Test fun gatingOrderChecksFinanceSwitchBeforePermissionAndNeverReads() {
        val prefs = FakePrefs(enabled = false)
        val reader = FakeReader(allowed = false)
        val poster = FakePoster()
        val importer = FinanceImporter(prefs, reader, poster, { nowMs })

        val off = importer.import("act-1", validRequest())
        assertEquals(FinanceOutcome.NotSetUp, off)
        assertEquals("not_set_up", off.toJson().getString("outcome"))
        assertEquals(0, reader.readCalls)
        assertEquals(0, poster.postCalls)

        prefs.enabled = true
        val noPerm = importer.import("act-2", validRequest())
        assertEquals(FinanceOutcome.PermissionMissing, noPerm)
        assertEquals("permission_missing", noPerm.toJson().getString("outcome"))
        assertEquals(0, reader.readCalls)
        assertEquals(0, poster.postCalls)
    }

    @Test fun dateWindowSinceDaysBeatsMarkBeatsNinetyDaysWithOverlap() {
        val mark = nowMs - 10L * FinanceLimits.MS_PER_DAY
        assertEquals(
            nowMs - 14L * FinanceLimits.MS_PER_DAY,
            FinanceWindow.startMs(nowMs, sinceDays = 14, lastImportMarkMs = mark),
        )
        assertEquals(
            mark - FinanceLimits.OVERLAP_DAYS * FinanceLimits.MS_PER_DAY,
            FinanceWindow.startMs(nowMs, sinceDays = null, lastImportMarkMs = mark),
        )
        assertEquals(
            nowMs - FinanceLimits.FIRST_IMPORT_DAYS * FinanceLimits.MS_PER_DAY,
            FinanceWindow.startMs(nowMs, sinceDays = null, lastImportMarkMs = null),
        )
    }

    @Test fun selectionBuilderRestrictsToPayloadSendersOnly() {
        val sel = FinanceSelection.build(listOf("MTNMobMoney", "AirtelMoney"), 123456L)
        assertEquals("address COLLATE NOCASE IN (?,?) AND date > ?", sel.where)
        assertEquals(listOf("MTNMobMoney", "AirtelMoney", "123456"), sel.args)
        assertFalse(sel.args.any { it.equals("OtherSender", ignoreCase = true) })
    }

    @Test fun repeatedRequestIdDoesNotReadOrPostTwice() {
        val prefs = FakePrefs(enabled = true)
        val reader = FakeReader(allowed = true, messages = listOf(FinanceMessage("MTNMobMoney", nowMs - 1000L, "You received UGX 5000")))
        val poster = FakePoster()
        val importer = FinanceImporter(prefs, reader, poster, { nowMs })

        val first = importer.import("act-1", validRequest())
        assertTrue(first is FinanceOutcome.AlreadySettled)
        assertEquals(1, reader.readCalls)
        assertEquals(1, poster.postCalls)

        val second = importer.import("act-2", validRequest())
        assertTrue(second is FinanceOutcome.AlreadySettled)
        assertEquals(1, reader.readCalls)
        assertEquals(1, poster.postCalls)
    }

    @Test fun emptyMessagesStillPostsAndDoesNotFail() {
        val prefs = FakePrefs(enabled = true)
        val reader = FakeReader(allowed = true, messages = emptyList())
        val poster = FakePoster(counts = FinanceCounts(0, 0, 0, 0, 0))
        val importer = FinanceImporter(prefs, reader, poster, { nowMs })

        val out = importer.import("act-empty", validRequest())
        assertTrue(out is FinanceOutcome.AlreadySettled)
        assertEquals(1, poster.postCalls)
        assertEquals(0, poster.lastPayload!!.getJSONArray("messages").length())
        assertNull(prefs.markMs)
        assertEquals(1, prefs.recordCalls)
    }

    @Test fun readAndUploadFailuresReturnReadFailedWithFixedReason() {
        val prefs = FakePrefs(enabled = true)
        val failRead = FinanceImporter(prefs, FakeReader(allowed = true, fail = true), FakePoster(), { nowMs })
        val readOut = failRead.import("act-r", validRequest()) as FinanceOutcome.ReadFailed
        assertEquals("read_failed", readOut.code)
        assertEquals(FinanceLimits.REASON_SMS_READ_FAILED, readOut.reason)
        assertEquals(FinanceLimits.REASON_SMS_READ_FAILED, readOut.toJson().getString("reason"))

        val failUpload = FinanceImporter(prefs, FakeReader(allowed = true), FakePoster(fail = true), { nowMs })
        val uploadOut = failUpload.import("act-u", validRequest()) as FinanceOutcome.ReadFailed
        assertEquals("read_failed", uploadOut.code)
        assertEquals(FinanceLimits.REASON_UPLOAD_FAILED, uploadOut.reason)
        assertEquals(FinanceLimits.REASON_UPLOAD_FAILED, uploadOut.toJson().getString("reason"))
    }

    @Test fun messageBodyNeverReachesLogger() {
        val secretBody = "CONFIDENTIAL TXN 99887766 UGX 450000 from Jane Doe 0772000111"
        val logs = mutableListOf<String>()
        val prefs = FakePrefs(enabled = true)
        val reader = FakeReader(
            allowed = true,
            messages = listOf(FinanceMessage("MTNMobMoney", nowMs - 5000L, secretBody)),
        )
        val poster = FakePoster(counts = FinanceCounts(1, 0, 1, 1, 1))
        val importer = FinanceImporter(prefs, reader, poster, { nowMs }, { logs += it })

        importer.import("act-log-1", validRequest())

        assertTrue(logs.isNotEmpty())
        for (line in logs) {
            assertFalse("body leaked to log: $line", line.contains("CONFIDENTIAL"))
            assertFalse("txn id leaked to log: $line", line.contains("99887766"))
            assertFalse("amount leaked to log: $line", line.contains("450000"))
            assertFalse("name leaked to log: $line", line.contains("Jane Doe"))
            assertFalse("sender leaked to log: $line", line.contains("MTNMobMoney"))
        }
    }

    @Test fun handlerSkipsResultPostWhenServerAlreadySettledImport() = runBlocking {
        val acks = mutableListOf<String>()
        val results = mutableListOf<Pair<String, JSONObject>>()
        val link = object : DeviceActionLink {
            override suspend fun ack(actionId: String) { acks += actionId }
            override suspend fun result(actionId: String, result: JSONObject) { results += actionId to result }
            override suspend fun pending() = emptyList<ChatEvent.DeviceAction>()
        }
        val prefs = FakePrefs(enabled = true)
        val reader = FakeReader(allowed = true, messages = listOf(FinanceMessage("MTNMobMoney", nowMs - 1000L, "secret body")))
        val poster = FakePoster()
        val module = FinanceModule(FinanceImporter(prefs, reader, poster, { nowMs }))
        val handler = DeviceActionHandler(link, DeviceActionRegistry(listOf(module)), { Instant.ofEpochMilli(nowMs) }, {})

        val action = ChatEvent.DeviceAction("act-ok", "t1", FinanceLimits.ACTION_NAME, 1, validPayload(), null)
        handler.handle(action)

        assertEquals(listOf("act-ok"), acks)
        assertEquals(1, poster.postCalls)
        assertTrue("must not post /result after HTTP 200 upload", results.isEmpty())
    }

    @Test fun automaticImportGatesReadsAndUsesTheSharedWindow() {
        val start = nowMs - 1000L
        val prefs = FakePrefs(markMs = start)
        val reader = FakeReader(messages = listOf(
            FinanceMessage("OtherSender", nowMs, "synthetic"),
            FinanceMessage("MTNMoMo", nowMs - 1, "synthetic"),
        ))
        val importer = AutomaticFinanceImport(prefs, reader, { payload ->
            val messages = payload.getJSONArray("messages")
            assertEquals(1, messages.length())
            assertEquals("MTNMoMo", messages.getJSONObject(0).getString("sender"))
            FinanceCounts(1, 0, 1, 1, 1)
        }, Any(), { nowMs })

        importer.run()
        prefs.automatic = true
        prefs.enabled = false
        importer.run()
        prefs.enabled = true
        reader.allowed = false
        importer.run()
        assertEquals(0, reader.readCalls)

        reader.allowed = true
        importer.run()
        assertEquals(FinanceLimits.ALLOWED_SENDERS, reader.lastSenders)
        assertEquals(FinanceWindow.startMs(nowMs, null, start), reader.lastSinceMs)
        assertEquals(nowMs - 1, prefs.markMs)
    }

    @Test fun automaticImportSkipsKnownWindowsAndUploadsLateOrSameTimestampMessages() {
        val mark = nowMs - 1000L
        val prefs = FakePrefs(markMs = mark).apply { automatic = true }
        val receipt = FinanceMessage("MTNMoMo", mark, "synthetic receipt")
        val sameTimestamp = receipt.copy(body = "synthetic statement")
        val late = sameTimestamp.copy(dateMs = mark - 1)
        val otherSender = late.copy(sender = "AirtelMoney")
        val reader = FakeReader(messages = listOf(receipt))
        val uploads = mutableListOf<List<String>>()
        val importer = AutomaticFinanceImport(prefs, reader, { payload ->
            val messages = payload.getJSONArray("messages")
            val bodies = List(messages.length()) { messages.getJSONObject(it).getString("body") }
            uploads += bodies
            FinanceCounts(bodies.size, 0, bodies.size, bodies.size, bodies.size)
        }, Any(), { nowMs })

        importer.run()
        reader.messages += FinanceMessage("OtherSender", nowMs, "unrelated synthetic SMS")
        importer.run()
        assertEquals(1, uploads.size)
        assertEquals(1, prefs.recordCalls)

        for (message in listOf(sameTimestamp, late, otherSender)) {
            reader.messages += message
            importer.run()
        }
        assertEquals(listOf(1, 2, 3, 4), uploads.map { it.size })
        assertEquals(listOf(receipt.body, sameTimestamp.body, late.body, otherSender.body), uploads.last())
        assertEquals(mark, prefs.markMs)

        importer.run()
        assertEquals(4, uploads.size)
        assertEquals(4, prefs.recordCalls)

        importer.clearPostedWindows()
        importer.run()
        assertEquals(5, uploads.size)
    }

    @Test fun manualImportDoesNotPostOrRememberAnActionWhenFinanceIsDisabledDuringRead() {
        val prefs = FakePrefs()
        val reader = FakeReader().apply { onRead = { prefs.enabled = false } }
        val poster = FakePoster()
        val importer = FinanceImporter(prefs, reader, poster)

        assertEquals(FinanceOutcome.NotSetUp, importer.import("synthetic-action", validRequest()))
        assertEquals(1, reader.readCalls)
        assertEquals(0, poster.postCalls)
        assertTrue(prefs.seenRequests.isEmpty())
        assertEquals(0, prefs.recordCalls)
    }

    @Test fun failedAutomaticBatchLeavesTheWholeWindowRetryable() {
        val prefs = FakePrefs(markMs = nowMs - 1000L).apply { automatic = true }
        val reader = FakeReader(messages = List(30) { FinanceMessage("MTNMoMo", nowMs, "synthetic") })
        var attempts = 0
        val importer = AutomaticFinanceImport(prefs, reader, { payload ->
            attempts++
            if (attempts == 2) throw FinanceUploadException()
            val seen = payload.getJSONArray("messages").length()
            FinanceCounts(seen, 0, seen, seen, seen)
        }, Any(), { nowMs })

        importer.run()
        assertEquals(0, prefs.recordCalls)
        assertEquals(nowMs - 1000L, prefs.markMs)
        importer.run()
        assertEquals(4, attempts)
        assertEquals(nowMs, prefs.markMs)
        assertEquals(30, prefs.lastCounts?.seen)
    }

    @Test fun turningOffAutomaticImportStopsTheNextBatch() {
        val prefs = FakePrefs().apply { automatic = true }
        val reader = FakeReader(messages = List(30) { FinanceMessage("MTNMoMo", nowMs, "synthetic") })
        var uploads = 0
        val importer = AutomaticFinanceImport(prefs, reader, {
            uploads++
            prefs.automatic = false
            FinanceCounts(25, 0, 25, 25, 25)
        }, Any())

        importer.run()
        assertEquals(1, uploads)
        assertEquals(25, reader.scannedRows)
        assertNull(prefs.markMs)
    }

    @Test fun originalSmsUsesTheExactTransactionFieldAndFiltersSenders() {
        val original = "Synthetic transfer. Transaction ID: 123456."
        val reader = FakeReader(messages = listOf(
            FinanceMessage("OtherSender", nowMs, original),
            FinanceMessage("AirtelMoney", nowMs, original),
            FinanceMessage("MTNMoMo", nowMs, "<#> ${original}"),
            FinanceMessage("MTNMoMo", nowMs, "Synthetic. ID: 1234567."),
            FinanceMessage("MTNMoMo", nowMs, "Synthetic phone number 123456."),
            FinanceMessage("mtnmomo", nowMs, original),
        ))
        assertEquals(original, FinanceOriginalSms.find(reader, reviewRow()))
        assertEquals(listOf("MTNMobMoney", "MTNMoMo"), reader.lastSenders)
        assertNull(FinanceOriginalSms.find(reader, reviewRow().copy(transactionId = "")))
        assertEquals(1, reader.readCalls)
    }

    @Test fun reviewSendsTheShownRevisionAndChecksEachOutcomeInOrder() {
        val row = reviewRow()
        val edit = row.confirmation(FinanceReviewFields("food", "cashout"))
        assertEquals(setOf("key", "rev", "category", "flow", "status"), edit.keys().asSequence().toSet())
        assertEquals(row.rev, edit.getString("rev"))
        assertEquals("confirmed", edit.getString("status"))
        assertEquals(setOf("key", "rev", "status"), row.confirmation(FinanceReviewFields(row.category, row.flow)).keys().asSequence().toSet())

        val edits = JSONArray()
        val results = JSONArray()
        listOf("applied", "stale", "missing", "ambiguous").forEachIndexed { i, outcome ->
            val key = "synthetic-$i"
            edits.put(JSONObject().put("key", key))
            results.put(JSONObject().put("key", key).put("result", outcome))
        }
        val body = JSONObject().put("results", results)
        assertEquals(FinanceReviewResult.entries, FinanceReview.results(body, edits))
        results.getJSONObject(0).put("key", "unexpected")
        assertThrows(org.json.JSONException::class.java) { FinanceReview.results(body, edits) }
    }

    private fun reviewRow() = FinanceReviewRow(
        "synthetic", "revision", "2026-01-01", "12:00", "mtn", "123456", "100", "unknown", "outflow",
    )

    @Test fun moduleClaimsOnlyFinanceImportAndRejectsDuplicateRegistration() {
        val module = FinanceModule(FinanceImporter(FakePrefs(), FakeReader(), FakePoster()))
        val duplicate = object : DeviceActionModule {
            override val actions = setOf(FinanceLimits.ACTION_NAME)
            override val wireVersion = 1
            override fun run(action: ChatEvent.DeviceAction): DeviceOutcome = error("unused")
        }
        try {
            DeviceActionRegistry(listOf(module, duplicate))
            fail("expected duplicate action registration to fail")
        } catch (expected: IllegalArgumentException) {
            assertTrue(expected.message!!.contains(FinanceLimits.ACTION_NAME))
        }
    }
}
