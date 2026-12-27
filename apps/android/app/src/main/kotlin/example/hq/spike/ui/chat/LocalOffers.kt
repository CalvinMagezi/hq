package example.hq.spike.ui.chat

import android.app.Application
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

/**
 * The questions the phone itself asks after something happened in the chat (set up the assistant, the calendar, a messaging app, a repo).
 * Each is asked once; [startResultTimer] shows the "Not now" line, and [onAccepted] lets the shell take the person to the setting.
 */
class LocalOffers(
    private val app: Application,
    private val state: MutableStateFlow<ChatUiState>,
    private val githubConnected: () -> Boolean,
    private val startResultTimer: () -> Unit,
    private val onAccepted: (LocalOfferKind) -> Unit,
) {
    fun checkAssistant() {
        // The two facts kept on this phone come first: the rest asks Android three times, and this runs on every return to the app.
        if (state.value.localOffer != null || !LaterAsksPrefs.voiceTurnDone(app) || LaterAsksPrefs.wasAsked(app, LocalOfferKind.Assistant)) return
        val show = LaterAskDecider.shouldOfferAssistantOnResume(
            hasLocalOffer = state.value.localOffer != null,
            voiceTurnDone = LaterAsksPrefs.voiceTurnDone(app),
            available = example.hq.spike.voice.AssistantRole.available(app),
            held = example.hq.spike.voice.AssistantRole.held(app),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Assistant),
        )
        if (show) state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Assistant)) }
    }

    fun maybeCalendar() {
        val show = CalendarAsk.shouldShow(
            isCalendarRequest = true,
            hasPermission = example.hq.spike.calendar.AndroidCalendarStore.hasPermission(app),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Calendar),
        )
        if (show) state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Calendar)) }
    }

    fun maybeMessaging(threadMatches: Boolean, stopped: Boolean) {
        val storedKeys = example.hq.spike.KeyVault.names(app)
        val hasRelay = TELEGRAM in storedKeys || DISCORD in storedKeys
        val show = LaterAskDecider.shouldOfferMessagingOnTurnEnd(
            state = state.value,
            hasRelayToken = hasRelay,
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Messaging),
            threadMatches = threadMatches,
            stopped = stopped,
        )
        if (show) state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Messaging)) }
    }

    fun maybeRepo(text: String) {
        val show = LaterAskDecider.shouldOfferRepoOnSubmit(
            fromComposer = true,
            sendSucceeded = true,
            text = text,
            githubConnected = githubConnected(),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Repo),
            hasLocalOffer = state.value.localOffer != null,
        )
        if (show) state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Repo)) }
    }

    fun answer(kind: LocalOfferKind, accepted: Boolean) {
        LaterAsksPrefs.markAsked(app, kind)
        val showNotNow = !accepted && kind != LocalOfferKind.Calendar
        state.update {
            it.copy(
                localOffer = null,
                offerResult = if (showNotNow) OfferResult.NotNow else it.offerResult,
            )
        }
        if (showNotNow) startResultTimer()
        if (accepted) onAccepted(kind)
    }

    private companion object {
        const val TELEGRAM = "HQ_RELAY__TELEGRAM_TOKEN"
        const val DISCORD = "HQ_RELAY__DISCORD_TOKEN"
    }
}
