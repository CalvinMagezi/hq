package example.hq.spike.data

import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject

/** One key in the Lockbox: what it is called and the only places it goes. HQ never sends the value to any app. */
data class LockboxItem(
    val name: String, val label: String, val sites: List<String>, val on: Boolean, val signIn: Boolean = false, val login: Boolean = false, val account: String = "",
    /** When its value last changed, in seconds. HQ renews a sign-in by itself, so a change is not always the owner's. */
    val updatedAt: Long = 0,
) {
    val isGoogle: Boolean get() = signIn && GOOGLE_SITE in sites

    val isGitHub: Boolean get() = signIn && name == "github" && GITHUB_SITE in sites

    /** A key the owner typed in for a tool. */
    val isKey: Boolean get() = !signIn && !login
}

private const val GOOGLE_SITE = "oauth2.googleapis.com"
private const val GITHUB_SITE = "api.github.com"

/** How far somebody may go with an item, least first (docs/security/LOCKBOX.md, "Levels"). */
enum class LockboxAccess(val wire: String) { Off("off"), Look("read"), Save("change"), Act("act") }

/** Somebody HQ can let use an item, as HQ writes it: `"helpers"`, `{"agent": name}` or `{"device": name}`. */
data class LockboxWho(val kind: String, val name: String = "") {
    fun wire(): Any = if (name.isEmpty()) kind else JSONObject().put(kind, name)

    companion object {
        fun read(value: Any?): LockboxWho? = when (value) {
            is String -> LockboxWho(value)
            is JSONObject -> value.keys().asSequence().firstOrNull()?.let { LockboxWho(it, value.optString(it, "")) }
            else -> null
        }
    }
}

/**
 * How far somebody other than HQ and the owner may go with an item, until [until] in seconds when it ends by itself.
 * [then] is the lasting level below one that ends, which holds again afterwards.
 */
data class LockboxPermission(val who: LockboxWho, val item: String, val access: LockboxAccess, val until: Long? = null, val then: LockboxAccess? = null)

/** Somebody the owner can set a level for. */
data class LockboxCaller(
    val who: LockboxWho, val name: String, val kind: Kind,
    /** The furthest level it can have. */
    val max: LockboxAccess,
    /** Where the owner said nothing its first use asks them. Otherwise it does not know the item. */
    val asks: Boolean,
    /** The owner set it to Off for everything there is, so a tool connected next starts Off for it too. */
    val shutOut: Boolean = false,
) {
    enum class Kind { Connection, Key, Helpers }
}

/** A level picked on the sheet that adds an item. */
data class LockboxChosen(val who: LockboxWho, val access: LockboxAccess)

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
    val callers: List<LockboxCaller> = emptyList(),
) {
    fun labelOf(name: String): String = items.firstOrNull { it.name == name }?.label ?: name
}

/** A key to put in. The values are in this object and the request only; its words never carry them. */
class NewLockboxKey(val name: String, val label: String, val sites: List<String>, val sendAs: String, val values: Map<String, String>, val replace: Boolean, val agents: List<LockboxChosen> = emptyList()) {
    override fun toString() = "NewLockboxKey($name)"
}

/** Where the owner has a Google client already: the computer, and its name for the setup there. */
data class GooglePlace(val computer: String, val setup: String) {
    /** The computer HQ itself runs on. */
    val here: Boolean get() = computer == "native" || computer == "local"
}

/** A Google sign-in to begin: a new one, or [again] with the name of one that is there. Its words never carry what was typed. */
class GoogleSignIn(
    val again: String, val clientId: String, val clientSecret: String, val maySave: Boolean, val agents: List<LockboxChosen> = emptyList(),
    /** Use the client that is there, instead of one typed here. */
    val from: GooglePlace? = null,
) {
    override fun toString() = "GoogleSignIn($again)"
}

/** The address at Google the owner signs in at. */
suspend fun HqClient.connectGoogle(s: GoogleSignIn): String {
    val body = JSONObject().put("again", s.again).put("client_id", s.clientId).put("client_secret", s.clientSecret)
        .put("reach", if (s.maySave) "read_and_save" else "read").putAgents(s.agents)
    s.from?.let { body.put("from", JSONObject().put("computer", it.computer).put("setup", it.setup)) }
    return send(authed("/api/lockbox/google/connect").post(json(body)).build()) { JSONObject(it).getString("url") }
}

/** The address the owner connects GitHub at, with how far each agent may go with it. */
suspend fun HqClient.connectGitHub(agents: List<LockboxChosen>): String =
    send(authed("/api/lockbox/github/connect").post(json(JSONObject().putAgents(agents))).build()) { JSONObject(it).getString("url") }

/** On which computers the owner has a client. It says nothing of the client. */
suspend fun HqClient.googleFound(): List<GooglePlace> = send(authed("/api/lockbox/google/found").build()) { parseGoogleFound(it) }

internal fun parseGoogleFound(text: String): List<GooglePlace> {
    val found = JSONObject(text).optJSONArray("found") ?: return emptyList()
    return List(found.length()) { found.getJSONObject(it) }.map { GooglePlace(it.getString("computer"), it.getString("setup")) }
}

suspend fun HqClient.finishGoogle(address: String): LockboxState = lockboxPost("google/finish", JSONObject().put("address", address))

/** A tool with an MCP server to connect: a new one, or [again] with the name of one that is there. Its words never carry what was typed. */
class ToolSignIn(val again: String = "", val label: String = "", val url: String = "", val clientId: String = "", val clientSecret: String = "", val onItsOwn: Boolean = false, val agents: List<LockboxChosen> = emptyList()) {
    override fun toString() = "ToolSignIn($again$label)"
}

/** The address the owner signs in at, or null when the tool wanted no sign-in and is connected. */
suspend fun HqClient.connectTool(s: ToolSignIn): String? {
    val body = JSONObject().put("again", s.again).put("label", s.label).put("url", s.url).put("client_id", s.clientId)
        .put("client_secret", s.clientSecret).put("on_its_own", s.onItsOwn).putAgents(s.agents)
    return send(authed("/api/lockbox/tools/connect").post(json(body)).build()) { JSONObject(it).optStringOrNull("url") }
}

suspend fun HqClient.finishTool(address: String): LockboxState = lockboxPost("tools/finish", JSONObject().put("address", address))

/** `GET /api/lockbox`. Every change below answers with the same whole state. */
suspend fun HqClient.lockbox(): LockboxState = send(authed("/api/lockbox").build(), parse = ::parseLockbox)

suspend fun HqClient.putLockboxKey(key: NewLockboxKey): LockboxState = lockboxPost(
    "items",
    JSONObject().put("name", key.name).put("label", key.label).put("sites", JSONArray(key.sites)).put("send_as", key.sendAs)
        .put("values", JSONObject(key.values)).put("replace", key.replace).putAgents(key.agents),
)

/** [csv] is the file a password manager exported, as it is. */
suspend fun HqClient.importLogins(csv: String): LockboxState =
    send(authed("/api/lockbox/logins/import").post(csv.toRequestBody("text/csv".toMediaType())).build(), parse = ::parseLockbox)

suspend fun HqClient.removeLockboxKey(name: String): LockboxState =
    send(authed("/api/lockbox/items/${encoded(name)}").delete().build(), parse = ::parseLockbox)

suspend fun HqClient.switchLockboxKey(name: String, on: Boolean): LockboxState = lockboxPost("items/${encoded(name)}/on", JSONObject().put("on", on))

suspend fun HqClient.shutLockbox(shut: Boolean): LockboxState = lockboxPost("shut", JSONObject().put("shut", shut))

suspend fun HqClient.takeBackLockbox(p: LockboxPermission): LockboxState =
    lockboxPost("permissions/remove", JSONObject().put("who", p.who.wire()).put("item", p.item))

/** One caller's level for one item, or for every tool and key when no [item] is named. */
suspend fun HqClient.setLockboxLevel(who: LockboxWho, access: LockboxAccess, item: String?, forSecs: Long? = null): LockboxState =
    lockboxPost("permissions", JSONObject().put("who", who.wire()).put("access", access.wire).apply { if (item != null) put("item", item); if (forSecs != null) put("for_secs", forSecs) })

/** Nothing picked is not sent, so HQ keeps to what it does for somebody nobody chose for. */
private fun JSONObject.putAgents(agents: List<LockboxChosen>): JSONObject =
    if (agents.isEmpty()) this else put("agents", JSONArray(agents.map { JSONObject().put("who", it.who.wire()).put("access", it.access.wire) }))

/** A browser HQ can sign in to, when it has to ask which. */
data class BrowserChoice(val computer: String, val profile: String, val label: String)

/** Where a "Sign in" press stands (`POST /api/lockbox/items/{name}/sign-in`). HQ types the login in the owner's Chrome. */
sealed interface LoginRun {
    val id: String

    /** The card waits for the owner's yes, here or in the inbox. */
    data class Waiting(override val id: String, val card: String, val title: String, val text: String) : LoginRun
    data class SigningIn(override val id: String) : LoginRun
    data class Choose(override val id: String, val choices: List<BrowserChoice>) : LoginRun
    data class Declined(override val id: String) : LoginRun
    data class Expired(override val id: String) : LoginRun
    data class Ended(override val id: String, val done: Boolean, val message: String) : LoginRun

    val going: Boolean get() = this is Waiting || this is SigningIn
}

suspend fun HqClient.signInWithLogin(name: String, where: BrowserChoice?): LoginRun {
    val body = JSONObject()
    if (where != null) body.put("computer", where.computer).put("profile", where.profile)
    return send(authed("/api/lockbox/items/${encoded(name)}/sign-in").post(json(body)).build(), parse = ::parseLoginRun)
}

suspend fun HqClient.loginRun(id: String): LoginRun = send(authed("/api/lockbox/sign-ins/${encoded(id)}").build(), parse = ::parseLoginRun)

internal fun parseLoginRun(text: String): LoginRun {
    val o = JSONObject(text)
    val id = o.optString("id", "")
    return when (val state = o.optString("state", "")) {
        "waiting" -> LoginRun.Waiting(id, o.optString("card", ""), o.optString("title", ""), o.optString("text", ""))
        "signing_in" -> LoginRun.SigningIn(id)
        "choose" -> LoginRun.Choose(id, o.optJSONArray("choices").objects().map { BrowserChoice(it.optString("computer", ""), it.optString("profile", ""), it.optString("label", "")) })
        "declined" -> LoginRun.Declined(id)
        "expired" -> LoginRun.Expired(id)
        else -> LoginRun.Ended(id, state == "done", o.optString("message", ""))
    }
}

private suspend fun HqClient.lockboxPost(path: String, body: JSONObject): LockboxState =
    send(authed("/api/lockbox/$path").post(json(body)).build(), parse = ::parseLockbox)

private fun encoded(name: String) = java.net.URLEncoder.encode(name, "UTF-8")

/** A level this app does not know is not shown as one it does. */
private fun access(o: JSONObject, name: String): LockboxAccess? = LockboxAccess.entries.firstOrNull { it.wire == o.optString(name, "") }

internal fun parseLockbox(text: String): LockboxState {
    val o = JSONObject(text)
    val accounts = o.optJSONObject("accounts")
    return LockboxState(
        items = o.optJSONArray("items").objects().map { i ->
            LockboxItem(i.getString("name"), i.optString("label", i.getString("name")), i.optJSONArray("origins").strings().map { it.removePrefix("https://") }, i.optBoolean("on", false), signIn = i.optString("kind", "") == "sign_in", login = i.optString("kind", "") == "website_login", account = accounts?.optString(i.getString("name"), "").orEmpty(), updatedAt = i.optLong("updated_at", 0))
        },
        shut = o.optBoolean("shut", false),
        trouble = o.optStringOrNull("trouble"),
        permissions = o.optJSONArray("permissions").objects().mapNotNull { p ->
            val who = LockboxWho.read(p.opt("who")) ?: return@mapNotNull null
            LockboxPermission(who, p.optString("item", ""), access(p, "access") ?: return@mapNotNull null, if (p.isNull("until")) null else p.optLong("until"), access(p, "then"))
        },
        uses = o.optJSONArray("uses").objects().map { u ->
            LockboxUse(u.optLong("at", 0), u.optString("who", ""), u.optString("item", ""), u.optString("what", ""), u.optBoolean("ok", false))
        },
        imported = o.optJSONObject("imported")?.let { LockboxImported(it.optInt("added"), it.optInt("changed"), it.optInt("same"), it.optInt("left_out")) },
        knownTools = o.optJSONArray("known_tools").objects().map { KnownTool(it.optString("label", ""), it.optString("url", "")) },
        callers = o.optJSONArray("callers").objects().mapNotNull { c ->
            val who = LockboxWho.read(c.opt("who")) ?: return@mapNotNull null
            val kind = when (c.optString("kind", "")) {
                "connection" -> LockboxCaller.Kind.Connection
                "helpers" -> LockboxCaller.Kind.Helpers
                else -> LockboxCaller.Kind.Key
            }
            LockboxCaller(who, c.optString("name", ""), kind, access(c, "max") ?: return@mapNotNull null, c.optBoolean("asks", false), c.optBoolean("shut_out", false))
        },
    )
}
