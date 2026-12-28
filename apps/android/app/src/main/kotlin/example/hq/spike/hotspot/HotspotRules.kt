package example.hq.spike.hotspot

/**
 * When a phone that stays at home turns its hotspot on and off (docs/POWER_CUTS.md). Pure: what the phone sees goes in,
 * what to do and when to look again come out, so every case is tested without a phone.
 *
 * The rules, in short: home Wi-Fi gone for [GRACE_MS] turns the hotspot on; a Wi-Fi with working internet for
 * [SETTLE_MS] turns it off again. Only a hotspot these rules turned on is ever turned off by them. The owner can also
 * ask HQ for it from away ([asked]).
 */
internal object HotspotRules {
    /** Long enough for a router restarting to come back. */
    const val GRACE_MS = 3 * 60_000L

    /** Wi-Fi has to stay up this long, with internet, before the hotspot goes: a router coming back flaps. */
    const val SETTLE_MS = 60_000L

    /** How often a running hotspot is checked against the battery and data limits. */
    const val CHECK_MS = 5 * 60_000L

    /** A phone whose Wi-Fi is off while its hotspot runs has to drop the hotspot to look: this often, for [LOOK_MS]. */
    const val LOOK_EVERY_MS = 15 * 60_000L
    const val LOOK_MS = 60_000L

    /** After Android refused, or something else turned the hotspot off (its own no-devices timer), try again this much later. */
    const val RETRY_MS = 15 * 60_000L

    /** Asked for while Wi-Fi was up, the hotspot stays this long before the rules would take it down again. */
    const val HOLD_MS = 2 * 60 * 60_000L

    /** Mobile data one power cut may use before the hotspot goes off. */
    const val DATA_LIMIT_BYTES = 3L * 1024 * 1024 * 1024

    /** At or below this the phone keeps itself alive instead. */
    const val BATTERY_FLOOR = 15

    /** [Online] is a Wi-Fi whose internet works; [Joined] is one without (a router that is up before its line is). */
    enum class Wifi { Online, Joined, None }

    /** Why the hotspot stays off until a working Wi-Fi is seen again. */
    enum class Block { Owner, DataLimit, Battery }

    enum class Why { WifiBack, Look, DataLimit, Battery, SwitchedOff }

    data class Sight(
        val now: Long,
        val wifi: Wifi,
        val hotspotOn: Boolean,
        /** False when Android turned Wi-Fi off to run the hotspot, so a returning router cannot be seen. */
        val wifiRadioOn: Boolean,
        val batteryPercent: Int?,
        val charging: Boolean,
        /** Mobile bytes since the phone started, or null when Android does not say. */
        val mobileBytes: Long?,
    )

    data class Memory(
        /** The last Wi-Fi this phone was on is home. */
        val atHome: Boolean = false,
        val goneSince: Long? = null,
        val onlineSince: Long? = null,
        /** The hotspot is on (or briefly off to look for Wi-Fi) because these rules turned it on. */
        val ours: Boolean = false,
        val blocked: Block? = null,
        val retryAt: Long = 0,
        val lookUntil: Long? = null,
        val lookAt: Long = 0,
        /** [Sight.mobileBytes] when this cut's first hotspot started. */
        val startBytes: Long? = null,
        /** The owner asked for the hotspot while Wi-Fi was up: keep it until then. */
        val heldUntil: Long? = null,
    )

    sealed class Act {
        data object Nothing : Act()
        data object Start : Act()
        data class Stop(val why: Why) : Act()
    }

    data class Step(val memory: Memory, val act: Act = Act.Nothing, val nextAt: Long? = null)

    /** Mobile data this cut has used, or null when it cannot be told (no start reading, or the phone restarted). */
    fun used(m: Memory, mobileBytes: Long?): Long? =
        if (m.startBytes == null || mobileBytes == null || mobileBytes < m.startBytes) null else mobileBytes - m.startBytes

    fun step(m: Memory, s: Sight, enabled: Boolean): Step {
        if (!enabled) {
            val act = if (m.ours && s.hotspotOn) Act.Stop(Why.SwitchedOff) else Act.Nothing
            return Step(Memory(atHome = m.atHome), act)
        }
        return when (s.wifi) {
            Wifi.Online -> online(m, s)
            Wifi.Joined -> joined(m, s)
            Wifi.None -> gone(m, s)
        }
    }

    /** The owner pressed Turn off: stay off until a working Wi-Fi is seen. */
    fun ownerStopped(m: Memory): Memory = m.copy(ours = false, blocked = Block.Owner, lookUntil = null, heldUntil = null)

    /** Android would not start it: try again later, not at once. */
    fun startFailed(m: Memory, now: Long): Memory = m.copy(ours = false, lookUntil = null, retryAt = now + RETRY_MS, heldUntil = null)

    /** A phone that is nearly flat does not start a hotspot, whoever asks. */
    fun tooLow(s: Sight): Boolean = lowBattery(s)

    /**
     * The owner asked HQ to turn the hotspot on. That beats an earlier Turn off and a spent data limit. With the automatic
     * switch off, the hotspot is left alone until the owner asks for it to go.
     */
    fun asked(m: Memory, s: Sight, enabled: Boolean): Step {
        // The owner's own hotspot, already up, stays theirs.
        if (s.hotspotOn && !m.ours) return Step(m)
        if (!s.hotspotOn && tooLow(s)) return Step(m)
        if (!enabled) return Step(Memory(atHome = m.atHome), if (s.hotspotOn) Act.Nothing else Act.Start)
        val held = if (s.wifi == Wifi.None) m.heldUntil else s.now + HOLD_MS
        if (s.hotspotOn) return Step(m.copy(heldUntil = held), nextAt = s.now + CHECK_MS)
        // A data limit that was reached starts again from here: this ask is the owner's leave to use more.
        val spent = m.blocked == Block.DataLimit
        val from = m.copy(blocked = null, retryAt = 0, lookUntil = null, lookAt = s.now + LOOK_EVERY_MS, heldUntil = held, startBytes = if (spent) null else m.startBytes)
        return start(from, s)
    }

    private fun online(m: Memory, s: Sight): Step {
        val since = m.onlineSince ?: s.now
        // A hotspot that is already off (a look) is nothing of ours any more: a Wi-Fi that drops again gets the grace time.
        val seen = m.copy(goneSince = null, onlineSince = since, lookUntil = null, ours = m.ours && s.hotspotOn)
        val held = seen.heldUntil
        if (seen.ours && held != null && s.now < held) return overLimit(seen, s) ?: Step(seen, nextAt = minOf(held, s.now + CHECK_MS))
        if (s.now - since < SETTLE_MS) return Step(seen, nextAt = since + SETTLE_MS)
        val act = if (m.ours && s.hotspotOn) Act.Stop(Why.WifiBack) else Act.Nothing
        return Step(Memory(atHome = m.atHome, onlineSince = since), act)
    }

    private fun joined(m: Memory, s: Sight): Step {
        val seen = m.copy(goneSince = null, onlineSince = null)
        // A look found the router: the hotspot stays off, and the next cut starts from the beginning.
        if (!s.hotspotOn) return Step(seen.copy(ours = false, lookUntil = null))
        if (!seen.ours) return Step(seen)
        // Still on beside a router with no line yet: the laptops keep their internet until it has one.
        return overLimit(seen, s) ?: Step(seen, nextAt = s.now + CHECK_MS)
    }

    private fun gone(m: Memory, s: Sight): Step {
        val since = m.goneSince ?: s.now
        val seen = m.copy(goneSince = since, onlineSince = null)
        return if (s.hotspotOn) running(seen, s) else off(seen, s, since)
    }

    private fun running(m: Memory, s: Sight): Step {
        // The owner's own hotspot is left alone.
        if (!m.ours) return Step(m.copy(lookUntil = null))
        overLimit(m, s)?.let { return it }
        // Asked for by the owner: not dropped to look for Wi-Fi until the hold is over.
        val lookFrom = maxOf(m.lookAt, m.heldUntil ?: 0)
        if (!s.wifiRadioOn && s.now >= lookFrom) {
            return Step(m.copy(lookUntil = s.now + LOOK_MS, lookAt = s.now + LOOK_EVERY_MS), Act.Stop(Why.Look), s.now + LOOK_MS)
        }
        val check = s.now + CHECK_MS
        val next = if (s.wifiRadioOn) check else minOf(check, lookFrom)
        return Step(m.copy(lookUntil = null), nextAt = next)
    }

    private fun off(m: Memory, s: Sight, since: Long): Step {
        if (m.lookUntil != null) {
            if (s.now < m.lookUntil) return Step(m, nextAt = m.lookUntil)
            return start(m.copy(lookUntil = null), s)
        }
        // It was ours and it is off without us asking: Android's own timer, or the owner.
        if (m.ours) return Step(m.copy(ours = false, retryAt = s.now + RETRY_MS, heldUntil = null), nextAt = s.now + RETRY_MS)
        val blocked = m.blocked.takeUnless { it == Block.Battery && s.charging }
        if (!m.atHome || blocked != null) return Step(m.copy(blocked = blocked))
        val due = maxOf(since + GRACE_MS, m.retryAt)
        if (s.now < due) return Step(m.copy(blocked = null), nextAt = due)
        if (lowBattery(s)) return Step(m.copy(blocked = Block.Battery))
        if ((used(m, s.mobileBytes) ?: 0) >= DATA_LIMIT_BYTES) return Step(m.copy(blocked = Block.DataLimit))
        return start(m.copy(blocked = null, lookAt = s.now + LOOK_EVERY_MS), s)
    }

    private fun start(m: Memory, s: Sight): Step {
        // A restart of the phone resets Android's counter, so the count starts again from the new reading.
        val from = m.startBytes?.takeIf { s.mobileBytes == null || s.mobileBytes >= it } ?: s.mobileBytes
        return Step(m.copy(ours = true, startBytes = from), Act.Start, s.now + CHECK_MS)
    }

    private fun lowBattery(s: Sight) = !s.charging && s.batteryPercent != null && s.batteryPercent <= BATTERY_FLOOR

    private fun overLimit(m: Memory, s: Sight): Step? {
        val why = when {
            lowBattery(s) -> Why.Battery
            (used(m, s.mobileBytes) ?: 0) >= DATA_LIMIT_BYTES -> Why.DataLimit
            else -> return null
        }
        val block = if (why == Why.Battery) Block.Battery else Block.DataLimit
        return Step(m.copy(ours = false, blocked = block, lookUntil = null, heldUntil = null), Act.Stop(why))
    }
}
