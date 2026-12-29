package example.hq.spike.update

import android.content.pm.PackageInstaller
import org.json.JSONException
import org.json.JSONObject

/** What the signed channel manifest (`android-channel.json`) says the newest APK is. */
data class ChannelManifest(
    val version: String,
    val versionCode: Long,
    val url: String,
    val sha256: String,
    val minSdk: Int,
    /** Rises with every manifest; one lower than the highest seen is a replay and is refused. */
    val seq: Long = 0,
    val issuedAt: String = "",
    /** The percent of phones that are offered this build by themselves, 0 to 100. */
    val rollout: Int = 100,
    val urgent: Boolean = false,
    /** Version codes pulled because they have a problem. */
    val withdrawn: List<Long> = emptyList(),
    /** What is new, by language: at most [UpdateLogic.NOTES_MAX_LINES] lines of [UpdateLogic.NOTES_MAX_CHARS] characters. */
    val notes: Map<String, List<String>> = emptyMap(),
    val size: Long = 0,
    val switches: Switches = Switches(),
    /** Optional builds for supported secondary packages from the same release. */
    val secondary: Map<SecondaryPackage, SecondaryEntry> = emptyMap(),
    /** Small files that turn an earlier app APK into this one. */
    val patches: List<ApkPatch> = emptyList(),
)

/** A patch from the APK with version code [from] to the one the entry it sits in describes. */
data class ApkPatch(val from: Long, val url: String, val size: Long, val sha256: String)

/** The supported secondary packages and their stable release asset names. */
enum class SecondaryPackage(val manifestKey: String) {
    Home("home"),
    Keys("keys"),
    /** hq and the web pages on their own (engine/HqBinary.kt): offered when only they changed. */
    Engine("engine");

    val packageName: String get() = "online.agenthq.$manifestKey"
    val apkName: String get() = "agent-hq-$manifestKey-android.apk"
}

/** The manifest's withdrawal list and rollout also govern each of these builds. */
data class SecondaryEntry(
    val versionCode: Long,
    val url: String,
    val sha256: String,
    val minSdk: Int,
    val size: Long,
    /** The engine only: the oldest app build it runs with. */
    val minApp: Long = 0,
    val patches: List<ApkPatch> = emptyList(),
)

/** Why a downloaded secondary APK is refused before Android's installer sees it. */
enum class SecondaryRefusal { Hash, Package, Version }

/** Remote switches in the signed manifest; each one defaults to the safe choice when the manifest does not name it. */
data class Switches(
    val installWithoutConfirm: Boolean = false,
    val lockScreenAssistant: Boolean = false,
    val lockScreenAssistOffModels: List<String> = emptyList(),
    val taskOutbox: Boolean = true,
    val startCoverRemoval: Boolean = true,
    val saveCopy: Boolean = true,
    /** Whether a checked update may install by itself while the owner is away; the owner's own switch must be on as well. */
    val autoInstall: Boolean = true,
) {
    fun lockScreenAssistAllowed(model: String): Boolean = lockScreenAssistant && lockScreenAssistOffModels.none { it.equals(model, true) }
}

/** What HQ's `/api/status/busy` says: whether a chat turn or a backup is running. */
data class BusyStatus(val busy: Boolean, val chatTurns: Int, val backup: Boolean)

/** Why an install is waiting, in the order the dialog names them. */
enum class BusyReason { Chat, Backup, Outbox, Download }

/** Why an update stopped, each with its own line and next step. */
enum class ProblemKind { Stopped, Blocked, AutoBlocker, NotVerified, NotAllowed, CheckFailed, NotInstalled, NoAnswer }

/** Which release stream the owner follows: `stable` is what an owner promoted, `main` is every build of main. */
enum class UpdateChannel(val id: String, val tag: String) {
    Stable("stable", "channel-stable"),
    Main("main", "channel-main");

    companion object {
        fun of(id: String?): UpdateChannel = entries.firstOrNull { it.id == id } ?: Stable
    }
}

sealed interface UpdateVerdict {
    data object UpToDate : UpdateVerdict
    data class Available(val manifest: ChannelManifest) : UpdateVerdict
    data class NeedsNewerAndroid(val minSdk: Int, val version: String = "") : UpdateVerdict

    /** The installed build was withdrawn; [fix] is the build that replaces it, when this manifest names one the phone can take. */
    data class InstalledWithdrawn(val version: String, val fix: ChannelManifest?) : UpdateVerdict

    /** A build this phone was offered was withdrawn before it was installed. */
    data class Pulled(val version: String) : UpdateVerdict
}

sealed interface UpdateState {
    data object Idle : UpdateState
    data object Checking : UpdateState
    data object UpToDate : UpdateState
    data class Available(val manifest: ChannelManifest) : UpdateState
    data class NeedsNewerAndroid(val minSdk: Int, val version: String = "") : UpdateState
    data class Busy(val manifest: ChannelManifest, val reason: BusyReason) : UpdateState
    data class Waiting(val manifest: ChannelManifest, val chats: Int) : UpdateState
    data class InstalledWithdrawn(val version: String, val fix: ChannelManifest?) : UpdateState
    data class Pulled(val version: String) : UpdateState
    data object Downloading : UpdateState
    /** This build has no release repo to ask. */
    data object Off : UpdateState
    /** The file is here and checked; Android's install is the only step left. */
    data class Downloaded(val manifest: ChannelManifest) : UpdateState
    /** The install or the check could not go on; [manifest] is what a tap tries again. */
    data class Problem(val kind: ProblemKind, val manifest: ChannelManifest? = null, val reason: String? = null) : UpdateState
    /** The file went to Android's installer and nothing is asked of the owner; Android answers, or [UpdateLogic.installQuiet] ends the wait. */
    data object Installing : UpdateState
    /** Android's installer is waiting for the owner's OK; one tap ([Updater.confirm]) shows it again, and a wait this long clears itself. */
    data class NeedsConfirm(val manifest: ChannelManifest) : UpdateState
    data class Failed(val reason: String) : UpdateState
}

/** The rules for the in-app updater that need no Android: reading the manifest, comparing builds, and when to ask. */
object UpdateLogic {
    /** The only place an APK may come from; a manifest that points anywhere else is refused even though its signature is good. */
    /** The release repo (`owner/repo`) comes from the build (`-Phq.releasesRepo`); empty means this build has no update source. */
    @Volatile var repo: String = example.hq.spike.BuildConfig.RELEASES_REPO
    fun enabled(): Boolean = Regex("[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+").matches(repo)
    private val RELEASES_URL get() = "https://github.com/$repo/releases/"
    val APK_URL_PREFIX get() = RELEASES_URL + "download/"
    const val CHANNEL_FILE = "android-channel.json"
    /** HQ releases several times a day and the ask is a few KB, so a fix is not a day late being seen. */
    const val CHECK_EVERY_MS = 6L * 60 * 60 * 1000

    /** A manifest is a few hundred bytes; this stops a wrong or hostile answer from filling memory. */
    const val MANIFEST_MAX_BYTES = 16L * 1024
    const val APK_MAX_BYTES = 200L * 1024 * 1024

    private const val HASH_CHUNK_BYTES = 64 * 1024
    private const val SHA256_HEX_CHARS = 64
    private const val VERSION_MAX_CHARS = 64
    const val NOTES_MAX_LINES = 3
    const val NOTES_MAX_CHARS = 120
    const val BUSY_PATH = "/api/status/busy"
    const val BUSY_POLL_MS = 10_000L

    const val STOPPED = "The install was stopped. Tap to try again."
    const val BLOCKED = "Android blocked the update. Tap to try again, then choose Install anyway if Play Protect asks."
    const val NOT_INSTALLED = "Android did not install the update."

    /** What the screen says after Android's installer answers; a stopped install is never shown as if nothing happened. */
    fun installOutcome(status: Int, message: String?): UpdateState = when (status) {
        PackageInstaller.STATUS_SUCCESS -> UpdateState.UpToDate
        PackageInstaller.STATUS_FAILURE_ABORTED -> UpdateState.Failed(STOPPED)
        PackageInstaller.STATUS_FAILURE_BLOCKED -> UpdateState.Failed(BLOCKED)
        else -> UpdateState.Failed(message?.takeIf { it.isNotBlank() } ?: NOT_INSTALLED)
    }

    /** How long an install may go without Android saying anything, with no confirm asked, before it is treated as lost. A real install takes seconds; the rest is room for Play Protect's own scan. */
    const val INSTALL_QUIET_MS = 5L * 60 * 1000

    /** How long Android's confirm may wait for a tap before it is put away and the update is offered again with one tap. */
    const val CONFIRM_WAIT_MS = 30L * 60 * 1000

    /** A session this young belongs to a run that may still be going; an older one found at start is nobody's. */
    const val SESSION_FRESH_MS = 60L * 1000

    /**
     * True when an install that started (or began waiting for a confirm) at [startedAt] has waited long enough: [needsConfirm] gives the
     * longer wait for an owner's tap. Nothing recorded, or a clock that moved back, counts as over: no wait that cannot be measured is kept.
     */
    fun installQuiet(startedAt: Long, now: Long, needsConfirm: Boolean): Boolean =
        startedAt <= 0 || now < startedAt || now - startedAt >= (if (needsConfirm) CONFIRM_WAIT_MS else INSTALL_QUIET_MS)

    /** At the app's start: a saved install session that is not fresh was left by a run that never heard the answer, so it is dropped. */
    fun sessionStale(startedAt: Long, now: Long): Boolean = startedAt <= 0 || now < startedAt || now - startedAt >= SESSION_FRESH_MS

    /**
     * Whether a saved install session found as a new one is about to start is left alone: only one that started moments
     * ago, and only against an install starting by itself. The owner's tap always gets a fresh one.
     */
    fun keepSavedSession(alive: Boolean, byItself: Boolean, startedAt: Long, now: Long): Boolean =
        alive && byItself && !sessionStale(startedAt, now)

    private const val REASON_MAX_CHARS = 80

    /** Android's word for why it refused, such as INSTALL_FAILED_INSUFFICIENT_STORAGE; its status number when it says nothing. */
    fun reasonOf(status: Int, message: String?): String? {
        if (status == PackageInstaller.STATUS_SUCCESS) return null
        val text = message.orEmpty().trim()
        return Regex("INSTALL_[A-Z0-9_]+").find(text)?.value
            ?: text.replace(Regex("\\s+"), " ").take(REASON_MAX_CHARS).ifEmpty { "status $status" }
    }

    /** Stable is "the latest release", which the Promote workflow keeps pointing at `channel-stable`; main is its own prerelease. */
    fun manifestUrl(channel: UpdateChannel): String = when (channel) {
        UpdateChannel.Stable -> RELEASES_URL + "latest/download/" + CHANNEL_FILE
        UpdateChannel.Main -> APK_URL_PREFIX + channel.tag + "/" + CHANNEL_FILE
    }

    /** The manifest, or null when anything in it is missing or unsafe. Call it only on bytes whose signature has been checked. */
    fun parse(text: String): ChannelManifest? = try {
        val o = JSONObject(text)
        val sw = o.optJSONObject("switches")
        val manifest = ChannelManifest(
            version = o.getString("version"),
            versionCode = o.getLong("versionCode"),
            url = o.getString("url"),
            sha256 = o.getString("sha256").lowercase(),
            minSdk = o.getInt("minSdk"),
            seq = o.optLong("seq", 0),
            issuedAt = o.optString("issuedAt", ""),
            rollout = o.optInt("rollout", 100),
            urgent = o.optBoolean("urgent", false),
            withdrawn = longs(o.optJSONArray("withdrawn")),
            notes = parseNotes(o.opt("notes")) ?: return null,
            size = o.optLong("size", 0),
            switches = Switches(
                installWithoutConfirm = sw?.optBoolean("installWithoutConfirm", false) ?: false,
                lockScreenAssistant = sw?.optBoolean("lockScreenAssistant", false) ?: false,
                lockScreenAssistOffModels = strings(sw?.optJSONArray("lockScreenAssistOffModels")),
                taskOutbox = sw?.optBoolean("taskOutbox", true) ?: true,
                startCoverRemoval = sw?.optBoolean("startCoverRemoval", true) ?: true,
                saveCopy = sw?.optBoolean("saveCopy", true) ?: true,
                autoInstall = sw?.optBoolean("autoInstall", true) ?: true,
            ),
            secondary = SecondaryPackage.entries.mapNotNull { pkg ->
                parseSecondary(o.optJSONObject(pkg.manifestKey), pkg)?.let { pkg to it }
            }.toMap(),
            patches = parsePatches(o.optJSONArray("patches")),
        )
        manifest.takeIf { valid(it) }
    } catch (_: JSONException) {
        null
    }

    /** A missing or malformed package entry is ignored independently of the other APKs. */
    private fun parseSecondary(o: JSONObject?, pkg: SecondaryPackage): SecondaryEntry? = try {
        o?.let {
            SecondaryEntry(
                it.getLong("versionCode"), it.getString("url"), it.getString("sha256").lowercase(), it.getInt("minSdk"), it.getLong("size"),
                it.optLong("minApp", 0), parsePatches(it.optJSONArray("patches")),
            )
        }?.takeIf { entry ->
            entry.versionCode > 0 && entry.minSdk > 0 && entry.size in 1..APK_MAX_BYTES && (pkg != SecondaryPackage.Engine || entry.minApp > 0) &&
                entry.sha256.length == SHA256_HEX_CHARS && entry.sha256.all { it in '0'..'9' || it in 'a'..'f' } &&
                apkUrlOk(entry.url) && secondaryAssetPath(entry.url, pkg)
        }
    } catch (_: JSONException) {
        null
    }

    /** A patch that is not safe or not whole is left out; the rest of the manifest stands. */
    private fun parsePatches(a: org.json.JSONArray?): List<ApkPatch> = List(a?.length() ?: 0) { a!!.optJSONObject(it) }.mapNotNull { o ->
        o?.let { ApkPatch(it.optLong("from", 0), it.optString("url"), it.optLong("size", 0), it.optString("sha256").lowercase()) }?.takeIf { p ->
            p.from > 0 && p.size in 1..APK_MAX_BYTES && p.sha256.length == SHA256_HEX_CHARS && p.sha256.all { it in '0'..'9' || it in 'a'..'f' } &&
                p.url.startsWith(APK_URL_PREFIX) && p.url.endsWith(".patch") && ".." !in p.url && p.url.none { it.isWhitespace() }
        }
    }

    /** The patch for a phone that has [installed], when it is smaller than the [whole] APK. */
    fun patchFor(patches: List<ApkPatch>, installed: Long?, whole: Long): ApkPatch? = patches.firstOrNull { it.from == installed && it.size < whole }

    private fun secondaryAssetPath(url: String, pkg: SecondaryPackage): Boolean {
        val path = url.removePrefix(APK_URL_PREFIX)
        val tag = path.substringBefore('/')
        return tag.matches(Regex("v[0-9A-Za-z._-]+")) && path == "$tag/${pkg.apkName}"
    }

    /** APKs must come from the configured release repository. */
    private fun apkUrlOk(url: String): Boolean =
        url.startsWith(APK_URL_PREFIX) && url.none { it.isWhitespace() } && url.endsWith(".apk")

    /** Only offer upgrades to installed packages on supported devices within the manifest's rollout. */
    fun secondaryOffer(m: ChannelManifest, pkg: SecondaryPackage, installed: Long?, sdk: Int, bucket: Int = 0, ignoreRollout: Boolean = true): SecondaryEntry? {
        val entry = m.secondary[pkg] ?: return null
        val blocked = m.versionCode in m.withdrawn || entry.versionCode in m.withdrawn || (!ignoreRollout && bucket >= m.rollout)
        return entry.takeIf { installed != null && installed < it.versionCode && sdk >= it.minSdk && !blocked }
    }

    /**
     * The engine is offered only when it is newer than both the app on the phone and the app in this manifest (else the
     * app update brings the same hq), and the phone's app is new enough to run it. It need not be installed yet.
     */
    fun engineOffer(m: ChannelManifest, appCode: Long, installed: Long?, sdk: Int, bucket: Int = 0, ignoreRollout: Boolean = true): SecondaryEntry? {
        val entry = m.secondary[SecondaryPackage.Engine] ?: return null
        val blocked = m.versionCode in m.withdrawn || entry.versionCode in m.withdrawn || (!ignoreRollout && bucket >= m.rollout)
        return entry.takeIf {
            !blocked && sdk >= it.minSdk && it.versionCode > m.versionCode && it.versionCode > appCode && appCode >= it.minApp &&
                (installed == null || installed < it.versionCode)
        }
    }

    /**
     * Whether the keyboard, the launcher or the engine may update without a tap. Only an update of a package the app
     * itself installed, on Android 12 or newer (older ones always ask), on a free network, with the app out of sight
     * as long as for its own update. The keyboard and launcher also wait for the screen to be off, so neither vanishes
     * under a thumb; the engine waits until HQ is doing nothing, and no more often than the app restarts itself.
     */
    fun secondaryAutoOk(
        pkg: SecondaryPackage, allowed: Boolean, sdk: Int, installedByUs: Boolean, networkOk: Boolean,
        visible: Boolean, hiddenSince: Long, screenOn: Boolean, hubBusy: Boolean, lastAutoAt: Long, now: Long,
    ): Boolean {
        if (!allowed || sdk < 31 || !installedByUs || !networkOk) return false
        if (visible || (hiddenSince in 1..now && now - hiddenSince < AUTO_AWAY_MS)) return false
        return if (pkg == SecondaryPackage.Engine) !hubBusy && !(lastAutoAt in 1..now && now - lastAutoAt < AUTO_GAP_MS) else !screenOn
    }

    /** Match the signed digest, the requested package and the exact signed build. */
    fun secondaryRefusal(pkg: SecondaryPackage, sha256: String, archivePackage: String?, archiveCode: Long, entry: SecondaryEntry): SecondaryRefusal? = when {
        !sha256.equals(entry.sha256, ignoreCase = true) -> SecondaryRefusal.Hash
        archivePackage != pkg.packageName -> SecondaryRefusal.Package
        archiveCode != entry.versionCode -> SecondaryRefusal.Version
        else -> null
    }

    /** Lowercase hex SHA-256 of a file, read in chunks. */
    fun sha256Of(file: java.io.File): String {
        val digest = java.security.MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(HASH_CHUNK_BYTES)
            while (true) { val n = input.read(buffer); if (n < 0) break; digest.update(buffer, 0, n) }
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    private fun longs(a: org.json.JSONArray?): List<Long> = List(a?.length() ?: 0) { a!!.getLong(it) }
    private fun strings(a: org.json.JSONArray?): List<String> = List(a?.length() ?: 0) { a!!.getString(it) }

    /** Notes as a plain line (English) or by language; null when there are more than three lines or one is over 120 characters. */
    private fun parseNotes(v: Any?): Map<String, List<String>>? {
        val out = LinkedHashMap<String, List<String>>()
        when (v) {
            null, JSONObject.NULL -> return out
            is String -> out["en"] = listOf(v)
            is JSONObject -> for (lang in v.keys()) {
                val a = v.optJSONArray(lang)
                out[lang] = if (a != null) strings(a) else listOf(v.getString(lang))
            }
            else -> return null
        }
        return out.takeIf { m -> m.values.all { lines -> lines.size <= NOTES_MAX_LINES && lines.all { it.length <= NOTES_MAX_CHARS } } }
    }

    /** The notes for [lang], or the English ones. */
    fun notesFor(m: ChannelManifest, lang: String): List<String> = m.notes[lang] ?: m.notes["en"] ?: emptyList()

    /** True unless this manifest's seq is older than the highest one seen: a replayed old manifest must not undo a newer one. */
    fun seqOk(m: ChannelManifest, highestSeen: Long): Boolean = m.seq >= highestSeen

    private fun valid(m: ChannelManifest): Boolean = enabled() &&
        m.rollout in 0..100 && m.version.isNotBlank() && m.version.length <= VERSION_MAX_CHARS && m.version.none(Char::isWhitespace) &&
            m.versionCode > 0 && m.minSdk > 0 &&
            m.sha256.length == SHA256_HEX_CHARS && m.sha256.all { it in '0'..'9' || it in 'a'..'f' } &&
            apkUrlOk(m.url)

    /** A build is newer only by its version code: Android refuses to install anything that is not, and a version name proves nothing. */
    fun verdict(
        manifest: ChannelManifest, installedCode: Long, sdk: Int,
        bucket: Int = 0, ignoreRollout: Boolean = true, wasOffered: Boolean = false,
    ): UpdateVerdict {
        val candidate = manifest.versionCode
        if (installedCode in manifest.withdrawn) {
            val fix = manifest.takeIf { candidate > installedCode && candidate !in it.withdrawn && sdk >= it.minSdk }
            return UpdateVerdict.InstalledWithdrawn(installedCode.toString(), fix)
        }
        return when {
            candidate <= installedCode -> UpdateVerdict.UpToDate
            candidate in manifest.withdrawn -> if (wasOffered) UpdateVerdict.Pulled(manifest.version) else UpdateVerdict.UpToDate
            sdk < manifest.minSdk -> UpdateVerdict.NeedsNewerAndroid(manifest.minSdk, manifest.version)
            !ignoreRollout && bucket >= manifest.rollout -> UpdateVerdict.UpToDate
            else -> UpdateVerdict.Available(manifest)
        }
    }

    /** HQ's answer to the busy question, or null when it is not JSON of that shape. */
    fun parseBusy(text: String): BusyStatus? = try {
        val o = JSONObject(text)
        BusyStatus(o.getBoolean("busy"), o.optInt("chat_turns", 0), o.optBoolean("backup", false))
    } catch (_: JSONException) {
        null
    }

    /** The first thing that makes an install wait, in the order Chat, Backup, Outbox, Download; null when HQ is free. HQ not answering counts as free. */
    fun busyReason(busy: BusyStatus?, outboxWaiting: Boolean, downloading: Boolean): BusyReason? = when {
        busy != null && busy.chatTurns > 0 -> BusyReason.Chat
        busy != null && busy.backup -> BusyReason.Backup
        busy != null && outboxWaiting -> BusyReason.Outbox
        downloading -> BusyReason.Download
        else -> null
    }

    /** The waits between tries at fetching the small manifest, so one dropped connection is not a failed check. */
    private val CHECK_RETRY_MS = longArrayOf(1_500, 4_000)

    /** Runs [ask], again after a short wait when the connection failed. The last failure is the caller's. */
    fun <T> retrying(sleep: (Long) -> Unit = Thread::sleep, ask: () -> T): T {
        for (wait in CHECK_RETRY_MS) {
            try { return ask() } catch (_: java.io.IOException) { sleep(wait) }
        }
        return ask()
    }

    /** True when [CHECK_EVERY_MS] has passed since the last check, or the clock moved back past it. */
    fun due(lastCheckMs: Long, nowMs: Long): Boolean = lastCheckMs <= 0 || nowMs < lastCheckMs || nowMs - lastCheckMs >= CHECK_EVERY_MS

    /** Opening the app asks again once the last answer is this old, so a new version shows without a trip to Settings. */
    const val FOREGROUND_CHECK_MS = 6L * 60 * 60 * 1000

    /**
     * Whether coming back to the app should ask for a new version. Never before the first check, which the hub makes
     * ten minutes after it starts; after that, once the last answer is [FOREGROUND_CHECK_MS] old. The ask is a few KB
     * (the signed manifest); the app itself still downloads only when the owner taps Update.
     */
    fun foregroundDue(lastCheckMs: Long, nowMs: Long): Boolean =
        lastCheckMs > 0 && (nowMs < lastCheckMs || nowMs - lastCheckMs >= FOREGROUND_CHECK_MS)

    /** How long the app must be out of sight before an update installs by itself: long enough that "I just switched apps" never counts. */
    const val AUTO_AWAY_MS = 10L * 60 * 1000

    /** At least this long between two installs that went through by themselves, so a day of merged builds is not a day of restarts. An urgent build skips it. */
    const val AUTO_GAP_MS = 6L * 60 * 60 * 1000

    /** Why an update that could install by itself is not installing yet. */
    enum class AutoWait { Off, InUse, JustLeft, TooSoon }

    /**
     * Whether a checked update may install by itself right now, or what it waits for. [hiddenSince] is when the screen left sight;
     * [lastAutoAt] is when the last self-made install started (0 for none). A clock that moved back never blocks.
     */
    fun autoWait(allowed: Boolean, visible: Boolean, hiddenSince: Long, now: Long, lastAutoAt: Long, urgent: Boolean): AutoWait? = when {
        !allowed -> AutoWait.Off
        visible -> AutoWait.InUse
        hiddenSince in 1..now && now - hiddenSince < AUTO_AWAY_MS -> AutoWait.JustLeft
        !urgent && lastAutoAt in 1..now && now - lastAutoAt < AUTO_GAP_MS -> AutoWait.TooSoon
        else -> null
    }

    /** The come-back pop-up is for an install that began with the owner in the app this recently. */
    const val REOPEN_WINDOW_MS = 15L * 60 * 1000

    fun reopenDue(openAt: Long, now: Long): Boolean = openAt > 0 && now >= openAt && now - openAt <= REOPEN_WINDOW_MS

    /** How long to wait before asking [autoWait] again; 0 when there is nothing to wait for. */
    fun autoRetryIn(wait: AutoWait?, hiddenSince: Long, now: Long, lastAutoAt: Long): Long = when (wait) {
        AutoWait.JustLeft -> (hiddenSince + AUTO_AWAY_MS - now).coerceAtLeast(1_000)
        AutoWait.TooSoon -> (lastAutoAt + AUTO_GAP_MS - now).coerceAtLeast(1_000)
        else -> 0
    }

    /**
     * Whether an update is fetched by itself on this network: any but roaming, mobile data included, as the owner asked. An owner
     * who wants to be asked about every network only gets it unasked where it costs nothing.
     */
    fun autoDownloadOk(net: example.hq.spike.download.NetKind, askAnyNetwork: Boolean = false): Boolean = when (net) {
        example.hq.spike.download.NetKind.None, example.hq.spike.download.NetKind.Roaming -> false
        example.hq.spike.download.NetKind.Free -> true
        else -> !askAnyNetwork
    }

    /** The Android release name for an API level, because owners know "Android 10", not "29". */
    fun androidName(sdk: Int): String = androidNumber(sdk)?.let { "Android $it" } ?: "a newer Android"

    /** The release number alone ("8.1", "12L"), or null for a level this table does not know yet. */
    fun androidNumber(sdk: Int): String? = when (sdk) {
        26 -> "8.0"
        27 -> "8.1"
        28 -> "9"
        29 -> "10"
        30 -> "11"
        31 -> "12"
        32 -> "12L"
        33 -> "13"
        34 -> "14"
        35 -> "15"
        36 -> "16"
        else -> null
    }

    /** What Android's installer answered, as a problem; null for success. Samsung's Auto Blocker and a failed signature check are named. */
    fun problemOf(status: Int, message: String?): ProblemKind? {
        val m = message.orEmpty()
        return when {
            status == PackageInstaller.STATUS_SUCCESS -> null
            m.contains("auto blocker", true) -> ProblemKind.AutoBlocker
            status == PackageInstaller.STATUS_FAILURE_ABORTED -> ProblemKind.Stopped
            status == PackageInstaller.STATUS_FAILURE_BLOCKED -> ProblemKind.Blocked
            m.contains("verif", true) || m.contains("developer", true) -> ProblemKind.NotVerified
            else -> ProblemKind.NotInstalled
        }
    }

    /** The line Settings shows for a state; failures say what to do, not what the code did. */
    fun words(state: UpdateState): String = when (state) {
        UpdateState.Idle -> "Not checked yet"
        UpdateState.Checking -> "Checking\u2026"
        UpdateState.UpToDate -> "Up to date"
        is UpdateState.Available -> "Version ${state.manifest.version} is ready"
        is UpdateState.NeedsNewerAndroid -> "A newer version needs ${androidName(state.minSdk)} or newer."
        // The new states are worded from the string catalogue, which needs a Context: see wordsFor.
        is UpdateState.Busy, is UpdateState.Waiting, is UpdateState.InstalledWithdrawn, is UpdateState.Pulled, is UpdateState.NeedsConfirm -> ""
        UpdateState.Downloading -> "Downloading\u2026"
        UpdateState.Installing -> "Installing the update. HQ restarts in a moment."
        UpdateState.Off, is UpdateState.Downloaded, is UpdateState.Problem -> ""
        is UpdateState.Failed -> state.reason
    }

    /** [words] for every state, with the catalogue's text for the ones that wait, are withdrawn or were pulled. */
    fun wordsFor(context: android.content.Context, state: UpdateState): String {
        val r = context.resources
        return when (state) {
            is UpdateState.Busy -> context.getString(
                when (state.reason) {
                    BusyReason.Chat -> example.hq.spike.R.string.update_busy_chat
                    BusyReason.Backup -> example.hq.spike.R.string.update_busy_backup
                    BusyReason.Outbox -> example.hq.spike.R.string.update_busy_outbox
                    BusyReason.Download -> example.hq.spike.R.string.update_busy_download
                },
            )
            is UpdateState.Waiting -> if (state.chats > 0) r.getQuantityString(example.hq.spike.R.plurals.update_waiting_chats, state.chats, state.chats.toString()) else context.getString(example.hq.spike.R.string.update_waiting_other)
            is UpdateState.InstalledWithdrawn -> context.getString(example.hq.spike.R.string.update_withdrawn_title, state.version)
            is UpdateState.Pulled -> context.getString(example.hq.spike.R.string.update_pulled_body, state.version)
            UpdateState.Off -> context.getString(example.hq.spike.R.string.upd_l_off)
            is UpdateState.Downloaded -> context.getString(example.hq.spike.R.string.upd_l_downloaded, state.manifest.version)
            is UpdateState.NeedsConfirm -> context.getString(example.hq.spike.R.string.upd_l_confirm, state.manifest.version)
            UpdateState.Installing -> context.getString(example.hq.spike.R.string.upd_l_installing)
            is UpdateState.Problem -> withReason(context, state, context.getString(
                when (state.kind) {
                    ProblemKind.Stopped -> example.hq.spike.R.string.upd_l_stopped
                    ProblemKind.Blocked -> example.hq.spike.R.string.upd_l_blocked
                    ProblemKind.AutoBlocker -> example.hq.spike.R.string.upd_l_auto_blocker
                    ProblemKind.NotVerified -> example.hq.spike.R.string.upd_l_not_verified
                    ProblemKind.NotAllowed -> example.hq.spike.R.string.upd_l_not_allowed
                    ProblemKind.CheckFailed -> example.hq.spike.R.string.upd_l_check_failed
                    ProblemKind.NotInstalled -> example.hq.spike.R.string.upd_l_not_installed
                    ProblemKind.NoAnswer -> example.hq.spike.R.string.upd_l_no_answer
                },
            ))
            UpdateState.Idle -> context.getString(example.hq.spike.R.string.upd_l_not_checked)
            UpdateState.Checking -> context.getString(example.hq.spike.R.string.upd_l_checking)
            UpdateState.UpToDate -> context.getString(example.hq.spike.R.string.upd_l_up_to_date)
            is UpdateState.NeedsNewerAndroid -> androidNumber(state.minSdk)?.let { context.getString(example.hq.spike.R.string.upd_l_too_old, state.version, it) } ?: context.getString(example.hq.spike.R.string.upd_l_too_old_unnamed, state.version)
            else -> words(state)
        }
    }

    /** Why the update information did not arrive, in words the owner can act on. */
    fun checkCause(context: android.content.Context, e: java.io.IOException): String = when (e) {
        is java.net.UnknownHostException -> context.getString(example.hq.spike.R.string.upd_c_no_address)
        is java.net.ConnectException, is java.net.NoRouteToHostException -> context.getString(example.hq.spike.R.string.upd_c_no_connect)
        // OkHttp's own timeouts are an InterruptedIOException; a socket's is a subclass of it.
        is java.io.InterruptedIOException -> context.getString(example.hq.spike.R.string.upd_c_slow)
        is javax.net.ssl.SSLException -> context.getString(example.hq.spike.R.string.upd_c_secure)
        else -> context.getString(example.hq.spike.R.string.upd_c_dropped, e.javaClass.simpleName)
    }

    /** The owner stopping an install needs no explaining; every other refusal shows what Android said. */
    private fun withReason(context: android.content.Context, state: UpdateState.Problem, line: String): String =
        state.reason?.takeIf { state.kind != ProblemKind.Stopped }?.let { line + " " + context.getString(example.hq.spike.R.string.upd_l_reason, it) } ?: line
}
