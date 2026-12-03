package example.hq.spike.safe

import java.util.Random

/**
 * Turning on backups on the phone, as plain logic with no Android in it: the command that makes the backup words, the check that the
 * owner wrote them down, and the `backup:` block of `config.yaml`. The words are the only copy of the key, so none of this ever stores them.
 */
object BackupSetup {
    const val WORDS = 7

    /** Where backups are made on the phone, under the app's files folder, and how often. */
    const val DIR = "backups"
    const val KEY_FILE = "hqhome/backup.key"
    const val NEW_KEY_FILE = "hqhome/backup.key.new"
    const val EVERY_HOURS = 24

    /** The phone keeps two: the folder the owner chose keeps the history, and a phone short of room should not hold seven. */
    const val KEEP_ON_PHONE = 2

    /** The command that prints the seven words, once, on its standard output, and writes the key they make to [keyOut]. */
    fun command(lib: String, keyOut: String): List<String> = listOf(lib, "backup", "phrase", "--key-out", keyOut)

    /** The seven words from what the command printed, or null when it printed anything else. */
    fun words(output: String): List<String>? {
        val found = output.trim().split(Regex("\\s+"))
        return found.takeIf { it.size == WORDS && it.all { w -> w.isNotEmpty() && w.all { c -> c in 'a'..'z' || c == '-' } } }
    }

    /** Two different places in the seven words, in order, to ask the owner for. */
    fun positions(random: Random): Pair<Int, Int> {
        val first = random.nextInt(WORDS)
        var second = random.nextInt(WORDS - 1)
        if (second >= first) second++
        return minOf(first, second) to maxOf(first, second)
    }

    /** True when [typed] is the word at [position]. Capitals and spaces around it do not matter. */
    fun matches(words: List<String>, position: Int, typed: String): Boolean = words.getOrNull(position) == typed.trim().lowercase()

    sealed interface Result {
        class Written(val text: String) : Result

        /** The file already has a `backup:` of its own that is not the plain block form this writer replaces. */
        data object HasOwnBackup : Result
    }

    private val ANY_BACKUP = Regex("(?m)^backup\\s*:")

    /** A path that can sit inside double quotes in the file as it is. */
    fun safePath(path: String): Boolean = path.none { it == '"' || it == '\\' || it == '\n' || it == '\r' }

    fun block(dir: String, keyFile: String): String = buildString {
        appendLine("backup:")
        appendLine("  enabled: true")
        appendLine("  dir: \"$dir\"")
        appendLine("  key_file: \"$keyFile\"")
        appendLine("  every_hours: $EVERY_HOURS")
        appendLine("  keep: $KEEP_ON_PHONE")
        appendLine("  include_config: false")
    }

    /**
     * [existing] with the backup block added, or replacing the one in it. Everything else is kept as it was. A `backup:` written any
     * other way (a one-line `{...}` form, or two of them) is refused: adding a second key of the same name would stop HQ from starting.
     */
    fun withBackupBlock(existing: String, dir: String, keyFile: String): Result {
        if (!safePath(dir) || !safePath(keyFile)) return Result.HasOwnBackup
        val block = block(dir, keyFile)
        val found = ANY_BACKUP.findAll(existing).count()
        if (found == 0) {
            val lead = if (existing.isEmpty() || existing.endsWith("\n")) existing else existing + "\n"
            return Result.Written(lead + block)
        }
        val lines = existing.split("\n")
        val start = lines.indexOfFirst { it.startsWith("backup") && ANY_BACKUP.containsMatchIn(it) }
        if (found > 1 || lines[start].trimEnd() != "backup:") return Result.HasOwnBackup
        var end = start + 1
        while (end < lines.size && (lines[end].isBlank() || lines[end].first().isWhitespace())) end++
        // Blank lines after the block belong to what follows it.
        while (end > start + 1 && lines[end - 1].isBlank()) end--
        val before = lines.subList(0, start).joinToString("") { it + "\n" }
        val after = lines.subList(end, lines.size).joinToString("\n")
        return Result.Written(before + block + after)
    }
}
