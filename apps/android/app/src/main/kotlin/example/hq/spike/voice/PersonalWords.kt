package example.hq.spike.voice

import android.content.Context
import example.hq.spike.capture.writeAtomic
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
import online.agenthq.lexicon.WordList
import online.agenthq.lexicon.WordMemory

/**
 * The owner's own words on this phone, and the offers made from them when dictation may have misheard one. Everything stays on the
 * phone, in a file Android never backs up. All of it runs on one background thread: the word list takes a moment to load, and the
 * index is not thread safe.
 */
class PersonalWords internal constructor(
    private val file: File,
    private val words: () -> WordList,
    private val contacts: () -> List<String>,
    private val dispatcher: CoroutineDispatcher,
) {
    private val english by lazy { words().index }
    private val memory by lazy {
        WordMemory { english }.also { memory ->
            runCatching { if (file.exists()) memory.load(file.readText()) }
            memory.given("contacts", contacts())
        }
    }
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)

    /** Made from [memory] and kept until that changes: sorting out every name and contact again for each look is wasted work. */
    private var fixer: WordFixer? = null

    /** Something the owner sent. The caller leaves out what must not be kept: off the record, private, or shaped like a key. */
    fun learn(text: String) {
        scope.launch { if (memory.learn(text)) keep() }
    }

    /** The names one [source] shows now (topics, chats). */
    fun given(source: String, names: Collection<String>) {
        val held = names.toList()
        scope.launch { if (memory.given(source, held)) fixer = null }
    }

    fun reject(heard: String, option: String) {
        scope.launch { memory.reject(heard, option); keep() }
    }

    /** What may have been misheard between [from] and [to] of [text], placed in [text]. */
    suspend fun fixes(text: String, from: Int, to: Int): List<WordFix> = withContext(dispatcher) {
        val a = from.coerceIn(0, text.length)
        val b = to.coerceIn(a, text.length)
        val found = (fixer ?: WordFixer(english, memory.names(), memory.rejected().toSet()).also { fixer = it }).fixes(text.substring(a, b))
        found.map { it.copy(start = it.start + a, end = it.end + a) }
    }

    private fun keep() {
        fixer = null
        runCatching { file.parentFile?.mkdirs(); writeAtomic(file, memory.save()) }
    }

    companion object {
        @Volatile private var instance: PersonalWords? = null

        fun get(context: Context): PersonalWords = instance ?: synchronized(this) {
            instance ?: build(context.applicationContext).also { instance = it }
        }

        private fun build(app: Context) = PersonalWords(
            file = File(app.noBackupFilesDir, "speech/words.tsv"),
            words = { WordList.load(app.resources) },
            contacts = { AndroidContactsReader.names(app) },
            dispatcher = Executors.newSingleThreadExecutor { Thread(it, "hq-words").apply { isDaemon = true; priority = Thread.MIN_PRIORITY } }.asCoroutineDispatcher(),
        )
    }
}
