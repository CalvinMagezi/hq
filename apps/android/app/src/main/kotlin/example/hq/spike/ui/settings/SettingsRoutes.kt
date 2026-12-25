package example.hq.spike.ui.settings

/**
 * Where each `hq://settings/<screen>` name opens now that Settings Home is short. Old names still work: a page that became
 * a section opens the page that holds it, and a page one level down opens with its parent under it so Back goes up one step.
 */
object SettingsRoutes {
    /** Names that are not a page of their own any more, and the page that holds them today. */
    val ALIASES: Map<String, SettingsPage> = mapOf(
        "storedkeys" to SettingsPage.Keys,
        "speech" to SettingsPage.Assistant,
        "connectedtools" to SettingsPage.Computers,
        "tools" to SettingsPage.Computers,
        "backup" to SettingsPage.About,
        "updates" to SettingsPage.Update,
    )

    /** Aliases that point to a section inside a page rather than the top of the page. */
    val SECTION_ALIASES: Map<String, String> = mapOf(
        "storedkeys" to "storedkeys",
        "speech" to "speech",
        "connectedtools" to "connectedtools",
        "tools" to "connectedtools",
    )

    /** A resolved Settings route: the page stack to open, plus an optional section to scroll to. */
    data class RouteTarget(val stack: List<SettingsPage>, val section: String? = null)

    /** The page that holds each page one level down; it is the page Back returns to. */
    val PARENT: Map<SettingsPage, SettingsPage> = mapOf(
        SettingsPage.KeepRunning to SettingsPage.Background,
        // The phone's permission pages live under Permissions and privacy, not on Home.
        SettingsPage.Notifications to SettingsPage.Privacy,
        SettingsPage.Assistant to SettingsPage.Privacy,
        SettingsPage.Calendar to SettingsPage.Privacy,
        SettingsPage.Contacts to SettingsPage.Privacy,
        SettingsPage.Finance to SettingsPage.Privacy,
        SettingsPage.FinanceReview to SettingsPage.Finance,
        SettingsPage.CaptureWidgets to SettingsPage.Privacy,
        // Money sits with the AI service it pays for; the page that reads it is one level down.
        SettingsPage.Spending to SettingsPage.Keys,
        // What HQ may do holds the things HQ does by itself, so the full pages the chat cards link to stay one tap from Home.
        SettingsPage.Memory to SettingsPage.Safety,
        SettingsPage.Suggests to SettingsPage.Safety,
        SettingsPage.Topics to SettingsPage.Safety,
        SettingsPage.Reminders to SettingsPage.Safety,
        SettingsPage.Watches to SettingsPage.Safety,
        // Devices and accounts holds the chat apps and the computers.
        SettingsPage.Messaging to SettingsPage.Devices,
        SettingsPage.Computers to SettingsPage.Devices,
        SettingsPage.Origins to SettingsPage.Safety,
        SettingsPage.Access to SettingsPage.Safety,
        SettingsPage.Lockbox to SettingsPage.Safety,
        SettingsPage.Noticed to SettingsPage.Technical,
        SettingsPage.SetupApp to SettingsPage.Messaging,
        SettingsPage.PairApp to SettingsPage.Messaging,
    )

    /** What each page offers one level down: the screens draw these rows and the placement test counts them. */
    val CHILDREN: Map<SettingsPage, List<SettingsPage>> = PARENT.entries.groupBy({ it.value }, { it.key })

    /** The page a link name means, or null for a name Settings does not have. */
    fun page(name: String): SettingsPage? {
        val key = name.trim().lowercase()
        return ALIASES[key] ?: SettingsPage.entries.firstOrNull { it.name.equals(key, true) }
    }

    /** The pages to push, in order, to land on [name]; empty for Home, null for an unknown name. */
    fun stack(name: String): List<SettingsPage>? {
        val page = page(name) ?: return null
        if (page == SettingsPage.Home) return emptyList()
        return generateSequence(page) { PARENT[it] }.toList().asReversed()
    }

    /** The section key an alias points to, or null when the name opens the top of the page. */
    fun section(name: String): String? = SECTION_ALIASES[name.trim().lowercase()]

    /** The stack and optional section key for [name], or null for an unknown name. */
    fun resolve(name: String): RouteTarget? = stack(name)?.let { RouteTarget(it, section(name)) }

    /** Pages a link cannot open: they need a pairing or setup in progress, or are reached from a page above. */
    private val NOT_LINKABLE = setOf(SettingsPage.SetupApp, SettingsPage.PairApp, SettingsPage.Technical, SettingsPage.Noticed)

    /** Every name `hq://settings/<name>` accepts. */
    val NAMES: Set<String> get() = (SettingsPage.entries - NOT_LINKABLE).map { it.name.lowercase() }.toSet() + ALIASES.keys
}
