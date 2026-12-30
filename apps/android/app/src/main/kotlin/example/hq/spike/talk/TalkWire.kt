package example.hq.spike.talk

import org.json.JSONException
import org.json.JSONObject

/** Where the time of one answer went, in milliseconds. Numbers only, never words. */
data class TalkWaits(val turn: Long, val words: Long, val think: Long, val voice: Long) {
    val total: Long get() = turn + words + think + voice
}

/** Why the phone cannot hear or speak, by the names `hq_talk::wire::Trouble` has for them. */
enum class TalkTrouble(val wire: String) { Parts("parts"), NoMicrophone("no_microphone"), Silent("silent"), NoSpeaker("no_speaker"), Voice("voice") }

/** What the phone tells HQ: the events of `hq_talk::wire::Event`, one JSON object each. No sound is among them. */
sealed interface TalkEvent {
    data class Ready(val earbuds: Boolean) : TalkEvent
    data class Devices(val earbuds: Boolean) : TalkEvent
    data class Partial(val text: String) : TalkEvent
    /** How loud the person is, 0 to 100. It moves the picture on this phone and is not sent. */
    data class Level(val value: Int) : TalkEvent
    data class Heard(val turn: Long, val text: String) : TalkEvent
    data class Resumed(val turn: Long) : TalkEvent
    data class Sounding(val reply: Long, val waits: TalkWaits?) : TalkEvent
    data class CutIn(val reply: Long, val heard: String) : TalkEvent
    data class Spoken(val reply: Long) : TalkEvent
    data class NotNow(val reply: Long) : TalkEvent
    data class Failed(val why: TalkTrouble, val detail: String) : TalkEvent
}

/** What HQ asks of the phone's voice. */
sealed interface TalkCommand {
    /** [text] is what is written, [aloud] the same as it is read out. */
    data class Say(val reply: Long, val text: String, val aloud: String) : TalkCommand
    data class Said(val reply: Long) : TalkCommand
    data object Hush : TalkCommand
    data class Mute(val on: Boolean) : TalkCommand
    /** The person is thinking aloud: a pause is not the end of what they say. */
    data class Patient(val on: Boolean) : TalkCommand
    data object End : TalkCommand
}

/** What the person pressed or typed. */
object TalkAct {
    fun type(text: String) = act("type").put("text", text)
    fun quiet() = act("quiet")
    fun mute(on: Boolean) = act("mute").put("on", on)
    fun offRecord(on: Boolean) = act("off_record").put("on", on)
    fun plan(on: Boolean) = act("plan").put("on", on)
    fun pick(card: String, option: String) = act("pick").put("card", card).put("option", option)
    fun decline(card: String) = act("decline").put("card", card)
    fun end() = act("end")
    private fun act(name: String) = JSONObject().put("act", name)
}

/** One line from HQ. */
sealed interface TalkLine {
    /** The talk [id] has begun. With [cloud] a model of that provider's answers. */
    data class On(val id: String, val cloud: String? = null) : TalkLine
    /** There is no talk, and why. */
    data class No(val why: String) : TalkLine
    data class Do(val command: TalkCommand) : TalkLine
    data class Show(val shown: JSONObject) : TalkLine
}

object TalkWire {
    /** Replies HQ brings up by itself are numbered from here (`hq_talk::wire::OWN_REPLIES_FROM`). */
    const val OWN_REPLIES_FROM = 1L shl 32

    /** The line for [event], or null for what stays on the phone. */
    fun write(event: TalkEvent): JSONObject? = when (event) {
        is TalkEvent.Ready -> sound("ready", event.earbuds)
        is TalkEvent.Devices -> sound("devices", event.earbuds)
        is TalkEvent.Partial -> event("partial").put("text", event.text)
        is TalkEvent.Level -> null
        is TalkEvent.Heard -> event("heard").put("turn", event.turn).put("text", event.text)
        is TalkEvent.Resumed -> event("resumed").put("turn", event.turn)
        is TalkEvent.Sounding -> event("sounding").put("reply", event.reply).apply {
            event.waits?.let { put("waits", JSONObject().put("turn", it.turn).put("words", it.words).put("think", it.think).put("voice", it.voice)) }
        }
        is TalkEvent.CutIn -> event("cut_in").put("reply", event.reply).put("heard", event.heard)
        is TalkEvent.Spoken -> event("spoken").put("reply", event.reply)
        is TalkEvent.NotNow -> event("not_now").put("reply", event.reply)
        is TalkEvent.Failed -> event("failed").put("why", event.why.wire).put("detail", event.detail)
    }

    private fun event(name: String) = JSONObject().put("event", name)

    /** The names of the phone's own microphone and speaker tell HQ nothing it uses, so it gets plain words. */
    private fun sound(name: String, earbuds: Boolean) =
        event(name).put("microphone", "phone").put("speaker", if (earbuds) "earbuds" else "phone").put("earbuds", earbuds)

    /** Null for anything this app does not know, so a newer HQ does not break an older phone. */
    fun read(line: String): TalkLine? {
        val o = try { JSONObject(line) } catch (e: JSONException) { return null }
        return when {
            o.has("on") && !o.has("show") && !o.has("do") -> TalkLine.On(o.optString("on"), o.optString("cloud").ifEmpty { null })
            o.has("no") -> TalkLine.No(o.optString("no"))
            o.has("show") -> TalkLine.Show(o)
            else -> command(o)?.let { TalkLine.Do(it) }
        }
    }

    private fun command(o: JSONObject): TalkCommand? = when (o.optString("do")) {
        "say" -> o.optString("text").let { TalkCommand.Say(o.optLong("reply"), it, o.optString("aloud", it)) }
        "said" -> TalkCommand.Said(o.optLong("reply"))
        "hush" -> TalkCommand.Hush
        "mute" -> TalkCommand.Mute(o.optBoolean("on"))
        "patient" -> TalkCommand.Patient(o.optBoolean("on"))
        "end" -> TalkCommand.End
        else -> null
    }
}
