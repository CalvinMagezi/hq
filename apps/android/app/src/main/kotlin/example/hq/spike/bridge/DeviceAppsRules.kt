package example.hq.spike.bridge

import example.hq.spike.voice.ScreenContextRules

/**
 * What this phone says about its apps to the HQ it runs (`docs/plans/host-state-tools.md`, slice S6): the apps used lately, or the
 * apps with a launcher icon, by name. Pure: no `Context`, so each rule has a JVM test. The deny list is [ScreenContextRules.denied]
 * (banks, wallets, money apps, password managers, system screens, and HQ itself), applied to the package before a name is kept. The
 * list is written only when the hub asks, read once and deleted by the hub, and never kept here. Android does not say which apps
 * are open now, so nothing here claims it.
 */
object DeviceAppsRules {
    const val FILE = "device-apps.json"

    /** The hub writes the kind it wants (`recent` or `installed`) to this file beside the reply. */
    const val WANT = "device-apps.want"

    /** The most apps one reply names. */
    const val MAX = 100
    const val MAX_RECENT = 15
    private const val MAX_NAME = 60

    /** `recent` or `installed`; anything else is not asked for. */
    fun kindOf(text: String): String? = text.trim().takeIf { it == "recent" || it == "installed" }

    /** One app: its package (for the deny list only, never written), its name and its foreground time, when it has one. */
    data class App(val pkg: String, val label: String, val ms: Long = 0L)

    private fun name(label: String): String? =
        label.filter { !it.isISOControl() }.take(MAX_NAME).trim().takeIf { it.isNotEmpty() }

    private fun esc(s: String): String = buildString {
        for (c in s) when (c) {
            '"' -> append("\\\"")
            '\\' -> append("\\\\")
            else -> append(c)
        }
    }

    /** The apps that may be named: not denied, not HQ, with a name, each name once. */
    fun allowed(apps: List<App>, own: String): List<Pair<String, App>> =
        apps.filter { !ScreenContextRules.denied(it.pkg, own) }
            .mapNotNull { a -> name(a.label)?.let { it to a } }
            .distinctBy { it.first.lowercase() }

    /** The apps used lately, most time first; under a minute is noise. */
    fun recent(atSecs: Long, apps: List<App>, own: String): String {
        val rows = allowed(apps.filter { it.ms >= 60_000L }, own).sortedByDescending { it.second.ms }.take(MAX_RECENT)
        return report("recent", atSecs, rows.map { (n, a) -> "{\"name\":\"${esc(n)}\",\"minutes\":${a.ms / 60_000L}}" })
    }

    /** The apps with a launcher icon, by name. */
    fun installed(atSecs: Long, apps: List<App>, own: String): String {
        val rows = allowed(apps, own).sortedBy { it.first.lowercase() }.take(MAX)
        return report("installed", atSecs, rows.map { (n, _) -> "{\"name\":\"${esc(n)}\"}" })
    }

    private fun report(kind: String, atSecs: Long, items: List<String>): String =
        "{\"kind\":\"$kind\",\"at\":$atSecs,\"apps\":[${items.joinToString(",")}]}"

    /** The owner has not allowed it (`needs_usage_access`, `switch_off`) or the phone could not (`unreadable`). */
    fun refused(kind: String, atSecs: Long, why: String): String = "{\"kind\":\"$kind\",\"at\":$atSecs,\"why\":\"$why\"}"
}
