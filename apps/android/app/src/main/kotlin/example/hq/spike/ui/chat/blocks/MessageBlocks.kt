package example.hq.spike.ui.chat.blocks

enum class Align { Start, End, Center }

/** One block of a reply, in the order it appears. */
sealed interface Block {
    data class Paragraph(val text: String) : Block
    data class Heading(val level: Int, val text: String) : Block
    data class Quote(val text: String) : Block
    /** A list with the lists inside it, flattened: each item says how deep it sits. */
    data class Items(val items: List<ListItem>) : Block
    data class Code(val lang: String, val text: String, val closed: Boolean) : Block
    data class ChartBlock(val result: ChartParse, val source: String, val closed: Boolean) : Block
    data class Table(val headers: List<String>, val aligns: List<Align>, val rows: List<List<String>>) : Block
    data class Image(val alt: String, val src: String = "") : Block

    /** A `sheet` fence: [index] is its place among the sheets of the text, which is how hq finds it again. */
    /** A `tile` fence: one number from a sheet range, found again by its place among the tiles. */
    data class Tile(val info: String, val index: Int) : Block

    /** A `plot` fence: a chart drawn from a sheet range, found again by its place among the plots. */
    data class Plot(val info: String, val index: Int) : Block

    data class Sheet(val info: String, val source: String, val closed: Boolean, val index: Int) : Block
}

/** One line of a list: [number] for a numbered one, [checked] for a box to tick, neither for a bullet. */
data class ListItem(val depth: Int, val text: String, val number: Int? = null, val checked: Boolean? = null)

/**
 * Splits a reply into blocks the way marked does for the web app: fenced code (a `chart` fence or a Mermaid pie
 * becomes a chart), headings, quotes, lists, checklists, GFM tables, pictures, paragraphs. A fence that has not
 * closed yet while the reply is still [streaming] is returned with `closed = false` so it can say "Drawing the chart".
 */
fun parseBlocks(text: String, streaming: Boolean = false): List<Block> {
    val lines = text.lines()
    val out = mutableListOf<Block>()
    var i = 0
    val sheets = intArrayOf(0, 0, 0)
    while (i < lines.size) {
        val line = lines[i]
        val fence = FENCE.matchEntire(line)
        when {
            line.isBlank() -> i++
            fence != null -> i = fenced(lines, i, fence.groupValues[1], fence.groupValues[2], out, streaming, sheets)
            HEADING.matches(line) -> { val m = HEADING.matchEntire(line)!!; out += Block.Heading(m.groupValues[1].length, m.groupValues[2].trim()); i++ }
            HRULE.matches(line) -> i++
            IMAGE.matches(line) -> { IMAGE.matchEntire(line)!!.groupValues.let { out += Block.Image(it[1], it[2].trim()) }; i++ }
            line.contains('|') && i + 1 < lines.size && isTableRule(lines[i + 1]) -> i = table(lines, i, out)
            QUOTE.containsMatchIn(line) -> i = quote(lines, i, out)
            ITEM.matches(line) -> i = list(lines, i, out)
            else -> i = paragraph(lines, i, out)
        }
    }
    return out
}

/**
 * [next] with each block that equals the one at the same place in [held] replaced by that very block. A reply that is still arriving
 * is parsed again at every update; keeping the old instances lets the screen skip every block that did not change.
 */
fun shareBlocks(held: List<Block>, next: List<Block>): List<Block> {
    if (held.isEmpty()) return next
    var changed = held.size != next.size
    val out = next.mapIndexed { i, b ->
        val old = held.getOrNull(i)
        if (old != null && old == b) old else { changed = true; b }
    }
    return if (changed) out else held
}

private val FENCE = Regex("^\\s*```\\s*([\\w+-]*)(?:\\s+(.*?))?\\s*$")
private val CLOSING_FENCE = Regex("^\\s*```\\s*$")
private val HEADING = Regex("^(#{1,6})\\s+(.*)$")
private val HRULE = Regex("^\\s*([-*_])(\\s*\\1){2,}\\s*$")
private val IMAGE = Regex("^\\s*!\\[([^\\]]*)]\\(([^)]*)\\)\\s*$")
private val TABLE_RULE = Regex("^\\s*\\|?\\s*:?-+:?\\s*(\\|\\s*:?-+:?\\s*)*\\|?\\s*$")
/** One dash a column is enough, but then there has to be a pipe: a lone "-" is not a table. */
private fun isTableRule(line: String) = TABLE_RULE.matches(line) && (line.contains('|') || line.contains("---"))
private val QUOTE = Regex("^\\s*>")
private val BULLET = Regex("^\\s*[-*+]\\s+.*$")
private val QUOTE_MARK = Regex("^\\s*>\\s?")
/** Indent, marker, the space after it, an optional tick box, and the words. */
private val ITEM = Regex("^(\\s*)([-*+]|\\d{1,9}[.)])(\\s+)(?:\\[( |x|X)]\\s+)?(.*)$")
/** A numbered line may cut a paragraph short only when it starts a list at one, so "2019. It grew." stays a sentence. */
private val ORDERED_FIRST = Regex("^\\s*1[.)]\\s+.*$")
private val CELL_SPLIT = Regex("(?<!\\\\)\\|")

private fun fenced(lines: List<String>, start: Int, lang: String, info: String, out: MutableList<Block>, streaming: Boolean, sheets: IntArray): Int {
    var j = start + 1
    val body = mutableListOf<String>()
    while (j < lines.size && !CLOSING_FENCE.matches(lines[j])) { body += lines[j]; j++ }
    // Only a reply still arriving can have a fence that is about to close; a finished one never will.
    val closed = j < lines.size || !streaming
    // A fence inside a list item is indented with it; that indent is not part of the code.
    val indent = lines[start].takeWhile { it == ' ' }.length
    val text = body.joinToString("\n") { line -> line.drop(minOf(indent, line.takeWhile { it == ' ' }.length)) }
    out += when (lang.lowercase()) {
        "chart" -> Block.ChartBlock(if (closed) Charts.parse(text) else ChartParse.Bad("still arriving"), text, closed)
        "sheet" -> Block.Sheet(info, text, closed, sheets[0]++)
        "tile" -> Block.Tile(info, sheets[1]++)
        "plot" -> Block.Plot(info, sheets[2]++)
        "mermaid" -> Charts.parseMermaidPie(text).let { if (it is ChartParse.Ok) Block.ChartBlock(it, text, closed) else Block.Code(lang, text, closed) }
        else -> Block.Code(lang, text, closed)
    }
    return if (closed) j + 1 else j
}

private fun quote(lines: List<String>, start: Int, out: MutableList<Block>): Int {
    var j = start
    val body = mutableListOf<String>()
    while (j < lines.size && QUOTE.containsMatchIn(lines[j])) { body += lines[j].replaceFirst(QUOTE_MARK, ""); j++ }
    out += Block.Quote(body.joinToString("\n"))
    return j
}

private fun list(lines: List<String>, start: Int, out: MutableList<Block>): Int {
    val items = mutableListOf<ListItem>()
    /** Where the words of each enclosing item begin, outermost first: a marker at or past it sits inside. */
    val columns = mutableListOf<Int>()
    /** The last number at each depth, null under a bullet. */
    val numbers = mutableListOf<Int?>()
    var numbered = false
    var j = start
    while (j < lines.size) {
        val line = lines[j]
        if (line.isBlank()) {
            var k = j + 1
            while (k < lines.size && lines[k].isBlank()) k++
            val next = lines.getOrNull(k) ?: break
            val indented = next.takeWhile { it == ' ' }.length >= (columns.lastOrNull() ?: 0)
            when {
                ITEM.matches(next) && !HRULE.matches(next) -> j = k
                // A second paragraph of the last item.
                indented && !startsBlock(lines, k) -> { items[items.lastIndex] = items.last().let { it.copy(text = it.text + "\n" + next.trim()) }; j = k + 1 }
                else -> break
            }
            continue
        }
        if (HRULE.matches(line)) break
        val m = ITEM.matchEntire(line)
        if (m == null) {
            if (startsBlock(lines, j)) break
            // A wrapped line belongs to the item above it.
            items[items.lastIndex] = items.last().let { it.copy(text = it.text + " " + line.trim()) }
            j++
            continue
        }
        val (indent, marker, space, tick, words) = m.destructured
        while (columns.isNotEmpty() && indent.length < columns.last()) columns.removeAt(columns.lastIndex)
        val depth = columns.size
        columns += indent.length + marker.length + if (space.length > 4) 1 else space.length
        while (numbers.size > depth + 1) numbers.removeAt(numbers.lastIndex)
        while (numbers.size <= depth) numbers += null
        val written = marker.dropLast(1).toIntOrNull()
        // Numbers after bullets (or the other way round) are a new list, as they are on the web.
        if (depth == 0 && items.isNotEmpty() && (written != null) != numbered) break
        if (depth == 0) numbered = written != null
        numbers[depth] = written?.let { numbers[depth]?.plus(1) ?: it }
        val checked = if (tick.isEmpty()) null else tick != " "
        items += ListItem(depth, words.trim(), number = numbers[depth].takeIf { checked == null }, checked = checked)
        j++
    }
    out += Block.Items(items)
    return j
}

private fun table(lines: List<String>, start: Int, out: MutableList<Block>): Int {
    val headers = cells(lines[start])
    val aligns = cells(lines[start + 1]).map { c ->
        when { c.startsWith(":") && c.endsWith(":") -> Align.Center; c.endsWith(":") -> Align.End; else -> Align.Start }
    }
    var j = start + 2
    val rows = mutableListOf<List<String>>()
    while (j < lines.size && lines[j].isNotBlank() && lines[j].contains('|')) {
        val row = cells(lines[j])
        rows += List(headers.size) { row.getOrElse(it) { "" } }; j++
    }
    out += Block.Table(headers, List(headers.size) { aligns.getOrElse(it) { Align.Start } }, rows)
    return j
}

private fun cells(line: String): List<String> {
    val t = line.trim().removePrefix("|").removeSuffix("|")
    return t.split(CELL_SPLIT).map { it.replace("\\|", "|").trim() }
}

private fun paragraph(lines: List<String>, start: Int, out: MutableList<Block>): Int {
    var j = start
    val body = mutableListOf<String>()
    while (j < lines.size && lines[j].isNotBlank() && !startsBlock(lines, j)) { body += lines[j]; j++ }
    if (body.isEmpty()) { body += lines[start]; j = start + 1 }
    out += Block.Paragraph(body.joinToString("\n"))
    return j
}

private fun startsBlock(lines: List<String>, i: Int): Boolean {
    val l = lines[i]
    return i > 0 && (FENCE.matches(l) || HEADING.matches(l) || QUOTE.containsMatchIn(l) || BULLET.matches(l) || ORDERED_FIRST.matches(l) ||
        IMAGE.matches(l) || (l.contains('|') && i + 1 < lines.size && isTableRule(lines[i + 1])))
}
