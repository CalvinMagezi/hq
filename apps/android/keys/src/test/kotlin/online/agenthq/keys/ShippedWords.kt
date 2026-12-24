package online.agenthq.keys

import java.io.File
import online.agenthq.lexicon.WordList

/** The word lists the keyboard ships, read from the module so the tests run against the real data. */
internal val shippedWords: WordList by lazy { WordList(shipped("words_en"), shipped("words_extra")) }

private fun shipped(name: String): List<String> =
    listOf("../lexicon", "lexicon").map { File("$it/src/main/res/raw/$name.txt") }.first { it.exists() }.readLines().filter { it.isNotEmpty() }
