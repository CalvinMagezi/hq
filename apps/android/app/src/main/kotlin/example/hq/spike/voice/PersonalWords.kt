package example.hq.spike.voice

import android.content.Context
import example.hq.spike.contacts.AndroidContactsReader
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import online.agenthq.lexicon.WordFix
import online.agenthq.lexicon.WordFixer
import online.agenthq.lexicon.WordIndex
import online.agenthq.lexicon.WordMemory

/**
 * The owner's own words on this phone, and the offers made from them when dictation may have misheard one. Everything stays on the
 * phone, in a file Android never backs up. All of it runs on one background thread: the word list takes a moment to load, and the
 * index is not thread safe.
 */
class PersonalWords internal constructor(
    private val file: File,
    private val words: () -> List<String>,
    private val contacts: () -> List<String>,
    private val dispatcher: CoroutineDispatcher,
) {
    private val english by lazy { WordIndex(words()) }
    private val memory by lazy {
        WordMemory { english }.also { memory ->
            runCatching { if (file.exists()) memory.load(file.readText()) }
            memory.given("contacts", contacts())
        }
    }
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)

    /** Something the owner sent. The caller leaves out what must not be kept: off the record, private, or shaped like a key. */
    fun learn(text: String) {
        scope.launch { memory.learn(text); keep() }
    }

    /** The names one [source] shows now (topics, chats). */
    fun given(source: String, names: Collection<String>) {
        val held = names.toList()
        scope.launch { memory.given(source, held) }
    }

    fun reject(heard: String, option: String) {
        scope.launch { memory.reject(heard, option); keep() }
    }

    /** What may have been misheard between [from] and [to] of [text], placed in [text]. */
    suspend fun fixes(text: String, from: Int, to: Int): List<WordFix> = withContext(dispatcher) {
        val a = from.coerceIn(0, text.length)
        val b = to.coerceIn(a, text.length)
        WordFixer(english, memory.names(), memory.rejected()).fixes(text.substring(a, b)).map { it.copy(start = it.start + a, end = it.end + a) }
    }

    private fun keep() {
        // Written beside and moved over, so a phone that dies half way keeps the words it had.
        runCatching {
            file.parentFile?.mkdirs()
            val part = File(file.path + ".part")
            part.writeText(memory.save())
            if (!part.renameTo(file)) part.delete()
        }
    }

    companion object {
        @Volatile private var instance: PersonalWords? = null

        fun get(context: Context): PersonalWords = instance ?: synchronized(this) {
            instance ?: build(context.applicationContext).also { instance = it }
        }

        private fun build(app: Context) = PersonalWords(
            file = File(app.noBackupFilesDir, "speech/words.tsv"),
            words = { app.resources.openRawResource(online.agenthq.lexicon.R.raw.words_en).bufferedReader().useLines { lines -> lines.filter { it.isNotEmpty() }.toList() } },
            contacts = { AndroidContactsReader.names(app) },
            dispatcher = Executors.newSingleThreadExecutor { Thread(it, "hq-words").apply { isDaemon = true; priority = Thread.MIN_PRIORITY } }.asCoroutineDispatcher(),
        )
    }
}
