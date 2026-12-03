package example.hq.spike.safe

import java.io.File
import java.io.IOException
import org.json.JSONException
import org.json.JSONObject

/**
 * What the app remembers about the folder the owner chose for copies, in one small file in the app's own files. [tree] is the folder's
 * address as the system gave it, [name] what to call it on screen, [onPhone] whether it is on the phone itself (a copy there is lost
 * with the phone) and [last] how the newest try ended.
 */
class MirrorState(
    val tree: String,
    val name: String,
    val onPhone: Boolean,
    val last: MirrorOutcome? = null,
) {
    /** The reason the last try failed, or null when it did not, so the card says nothing about a folder that works. */
    val problem: MirrorOutcome? get() = last?.takeIf { it == MirrorOutcome.PlaceGone || it == MirrorOutcome.PlaceFull || it == MirrorOutcome.NotWhole }

    fun with(last: MirrorOutcome?) = MirrorState(tree, name, onPhone, last)

    fun toJson(): String = JSONObject().put("tree", tree).put("name", name).put("on_phone", onPhone).put("last", last?.name ?: JSONObject.NULL).toString()

    companion object {
        const val FILE = "backup-mirror.json"

        fun parse(text: String): MirrorState? = try {
            val o = JSONObject(text)
            val tree = o.optString("tree").takeIf { it.isNotBlank() }
            tree?.let {
                MirrorState(
                    it, o.optString("name"), o.optBoolean("on_phone"),
                    if (o.isNull("last")) null else MirrorOutcome.entries.firstOrNull { e -> e.name == o.optString("last") },
                )
            }
        } catch (_: JSONException) {
            null
        }

        fun read(filesDir: File): MirrorState? = try {
            File(filesDir, FILE).takeIf { it.isFile }?.readText()?.let(::parse)
        } catch (_: IOException) {
            null
        }

        /** Written through a temp file and a rename, so a kill cannot leave half a file that forgets the folder. */
        fun write(filesDir: File, state: MirrorState) {
            val tmp = File(filesDir, "$FILE.tmp")
            tmp.writeText(state.toJson())
            if (!tmp.renameTo(File(filesDir, FILE))) {
                tmp.delete()
                throw IOException("could not save the folder")
            }
        }

        fun clear(filesDir: File) {
            File(filesDir, FILE).delete()
        }
    }
}
