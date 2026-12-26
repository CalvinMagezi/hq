package example.hq.spike.data

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject

/** One key in the Lockbox: what it is called and the only places it goes. HQ never sends the value to any app. */
data class LockboxItem(val name: String, val label: String, val sites: List<String>, val on: Boolean, val signIn: Boolean = false, val login: Boolean = false, val account: String = "") {
    val isGoogle: Boolean get() = signIn && GOOGLE_SITE in sites

    /** A sign-in to another tool. */
    val isTool: Boolean get() = signIn && !isGoogle
}

private const val GOOGLE_SITE = "oauth2.googleapis.com"

/** How far somebody may go with an item, least first (docs/security/LOCKBOX.md, "Levels"). */
enum class LockboxAccess(val wire: String) { Off("off"), Look("read"), Save("change"), Act("act") }

/** How far somebody other than HQ and the owner may go with an item. [who] goes back to HQ as it came. */
data class LockboxPermission(val who: JSONObject, val whoName: String, val item: String, val access: LockboxAccess)

data class LockboxUse(val at: Long, val who: String, val item: String, val what: String, val ok: Boolean)

/** What became of a file of logins: numbers only. */
data class LockboxImported(val added: Int, val changed: Int, val same: Int, val leftOut: Int)

/** A tool whose address HQ knows. */
data class KnownTool(val label: String, val url: String)

data class LockboxState(
    val items: List<LockboxItem>,
    val shut: Boolean,
    /** Why nothing in it can be used now, in HQ's words. */
    val trouble: String?,
    val permissions: List<LockboxPermission>,
    val uses: List<LockboxUse>,
    /** Only on the answer to an import. */
    val imported: LockboxImported? = null,
    val knownTools: List<KnownTool> = emptyList(),
) {
    fun labelOf(name: String): String = items.firstOrNull { it.name == name }?.label ?: name
}

/** A key to put in. The values are in this object and the request only; its words never carry them. */
class NewLockboxKey(val name: String, val label: String, val sites: List<String>, val sendAs: String, val values: Map<String, String>, val replace: Boolean) {
    override fun toString() = "NewLockboxKey($name)"
}

/** A Google sign-in to begin: a new one, or [again] with the name of one that is there. Its words never carry what was typed. */
class GoogleSignIn(val again: String, val clientId: String, val clientSecret: String, val maySave: Boolean) {
    override fun toString() = "GoogleSignIn($again)"
}

/** The address at Google the owner signs in at. */
suspend fun HqClient.connectGoogle(s: GoogleSignIn): String {
    val body = JSONObject().put("again", s.again).put("client_id", s.clientId).put("client_secret", s.clientSecret)
        .put("reach", if (s.maySave) "read_and_save" else "read")
    return send(authed("/api/lockbox/google/connect").post(json(body)).build()) { JSONObject(it).getString("url") }
}

suspend fun HqClient.finishGoogle(address: String): LockboxState = lockboxPost("google/finish", JSONObject().put("address", address))

/** A tool with an MCP server to connect: a new one, or [again] with the name of one that is there. Its words never carry what was typed. */
class ToolSignIn(val again: String = "", val label: String = "", val url: String = "", val clientId: String = "", val clientSecret: String = "", val onItsOwn: Boolean = false) {
    override fun toString() = "ToolSignIn($again$label)"
}

/** The address the owner signs in at, or null when the tool wanted no sign-in and is connected. */
suspend fun HqClient.connectTool(s: ToolSignIn): String? {
    val body = JSONObject().put("again", s.again).put("label", s.label).put("url", s.url).put("client_id", s.clientId)
        .put("client_secret", s.clientSecret).put("on_its_own", s.onItsOwn)
    return send(authed("/api/lockbox/tools/connect").post(json(body)).build()) { JSONObject(it).optStringOrNull("url") }
}

suspend fun HqClient.finishTool(address: String): LockboxState = lockboxPost("tools/finish", JSONObject().put("address", address))

/** `GET /api/lockbox`. Every change below answers with the same whole state. */
suspend fun HqClient.lockbox(): LockboxState = send(authed("/api/lockbox").build(), parse = ::parseLockbox)

suspend fun HqClient.putLockboxKey(key: NewLockboxKey): LockboxState = lockboxPost(
    "items",
    JSONObject().put("name", key.name).put("label", key.label).put("sites", JSONArray(key.sites)).put("send_as", key.sendAs)
        .put("values", JSONObject(key.values)).put("replace", key.replace),
)

/** [csv] is the file a password manager exported, as it is. */
suspend fun HqClient.importLogins(csv: String): LockboxState =
    send(authed("/api/lockbox/logins/import").post(csv.toRequestBody("text/csv".toMediaType())).build(), parse = ::parseLockbox)

suspend fun HqClient.removeLockboxKey(name: String): LockboxState =
    send(authed("/api/lockbox/items/${encoded(name)}").delete().build(), parse = ::parseLockbox)

suspend fun HqClient.switchLockboxKey(name: String, on: Boolean): LockboxState = lockboxPost("items/${encoded(name)}/on", JSONObject().put("on", on))

suspend fun HqClient.shutLockbox(shut: Boolean): LockboxState = lockboxPost("shut", JSONObject().put("shut", shut))

suspend fun HqClient.takeBackLockbox(p: LockboxPermission): LockboxState =
    lockboxPost("permissions/remove", JSONObject().put("who", p.who).put("item", p.item))

private suspend fun HqClient.lockboxPost(path: String, body: JSONObject): LockboxState =
    send(authed("/api/lockbox/$path").post(json(body)).build(), parse = ::parseLockbox)

private fun encoded(name: String) = java.net.URLEncoder.encode(name, "UTF-8")

internal fun parseLockbox(text: String): LockboxState {
    val o = JSONObject(text)
    val accounts = o.optJSONObject("accounts")
    return LockboxState(
        items = o.optJSONArray("items").objects().map { i ->
            LockboxItem(i.getString("name"), i.optString("label", i.getString("name")), i.optJSONArray("origins").strings().map { it.removePrefix("https://") }, i.optBoolean("on", false), signIn = i.optString("kind", "") == "sign_in", login = i.optString("kind", "") == "website_login", account = accounts?.optString(i.getString("name"), "").orEmpty())
        },
        shut = o.optBoolean("shut", false),
        trouble = o.optStringOrNull("trouble"),
        permissions = o.optJSONArray("permissions").objects().mapNotNull { p ->
            // HQ and the owner need none, so what is listed is always a helper or a device: {"agent": name} or {"device": name}.
            val who = p.optJSONObject("who") ?: return@mapNotNull null
            val name = who.optStringOrNull("agent") ?: who.optStringOrNull("device") ?: return@mapNotNull null
            // A level this app does not know is not shown as one it does.
            val access = LockboxAccess.entries.firstOrNull { it.wire == p.optString("access", "") } ?: return@mapNotNull null
            LockboxPermission(who, name, p.optString("item", ""), access)
        },
        uses = o.optJSONArray("uses").objects().map { u ->
            LockboxUse(u.optLong("at", 0), u.optString("who", ""), u.optString("item", ""), u.optString("what", ""), u.optBoolean("ok", false))
        },
        imported = o.optJSONObject("imported")?.let { LockboxImported(it.optInt("added"), it.optInt("changed"), it.optInt("same"), it.optInt("left_out")) },
        knownTools = o.optJSONArray("known_tools").objects().map { KnownTool(it.optString("label", ""), it.optString("url", "")) },
    )
}
