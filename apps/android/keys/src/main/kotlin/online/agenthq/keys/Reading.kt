package online.agenthq.keys

import online.agenthq.lexicon.WordList
import kotlin.math.ln

/*
 * What a word the list does not hold was most likely meant to be. Each candidate is weighed by how common it is,
 * how often it follows the word before it, and how likely the thumb was to make that mistake. The word as typed is
 * weighed too, as a name or a word the list lacks. Only a clear winner is typed unasked.
 */

/** The numbers behind a [Reading], in natural-log units. Set from the measurements in CorrectionQualityTest. */
internal object Weigh {
    /** Added to a word's rank, so that the handful of commonest words do not swamp all the rest. */
    const val RANK_FLOOR = 20f
    /** The word has followed the one before it in this person's own typing. */
    const val OWN_PAIR = 3f
    /** How likely a word the list lacks is meant as typed, against the guesses. */
    const val AS_TYPED = -9.5f
    /** Taken off [AS_TYPED] for each letter of a long word, see [Reading.Companion.longer]. */
    const val PER_LETTER = 2f
    /**
     * How much of the pull of the word before counts against the letters being meant. Names follow "the" and "to"
     * as readily as words do, so little of it; between two guesses it counts in full.
     */
    const val TRUST = 0.2f
    /** How far the best guess must stand above the next to be typed unasked. */
    const val OVER_NEXT = 1.2f
    /** What a missed space costs. */
    const val SPLIT = 6.4f
}

/** A word [word] could have been: [score] is higher for likelier, [near] when it is one mistake away. */
internal class Guess(val word: String, val rank: Int, val score: Float, val cost: Float, val near: Boolean, val lift: Float = 0f)

/** The guesses for a word, [best] first, and the one that is [sure] enough to be typed unasked, if any. */
internal class Reading(val best: List<Guess>, val sure: String?) {
    val slipForACommonWord get() = sure != null && best.first().near && best.first().rank < VERY_COMMON

    companion object {
        private const val VERY_COMMON = 300
        private const val KEPT = 4
        /** Shorter than this, two mistakes leave too little of the word to go by. */
        private const val TWO_SLIPS_FROM = 4
        private const val SURE_TWO_SLIPS_FROM = 5
        private const val MOST_COST = 9.0f
        private const val SPLIT_RANK = 5_000
        /** The largest lift the pair table holds. */
        private const val MOST_LIFT = 12f
        private val cost = TypingCost()

        fun of(word: TypedWord, words: WordList, personal: Personal?, english: English): Reading {
            val pairs = english.pairs
            val typed = word.text.lowercase()
            val index = words.index
            val previous = word.previous?.let(index::rankOf) ?: -1
            val followers = word.previous?.let { personal?.next(it, 3) }.orEmpty().map { it.lowercase() }

            fun weight(rank: Int, text: String, after: Int): Float {
                var w = -ln(rank + Weigh.RANK_FLOOR) + pairs.lift(after, rank)
                if (text in followers) w += Weigh.OWN_PAIR
                return w
            }

            val best = ArrayList<Guess>(KEPT + 1)
            fun keep(guess: Guess) {
                var at = best.size
                while (at > 0 && best[at - 1].score < guess.score) at--
                if (at >= KEPT) return
                best.add(at, guess)
                if (best.size > KEPT) best.removeAt(KEPT)
            }

            index.near(typed, if (typed.length < TWO_SLIPS_FROM) 1 else 2) { rank, distance ->
                // The common part first: a word too rare to beat the last one kept is not worth spelling out.
                val most = -ln(rank + Weigh.RANK_FLOOR) + MOST_LIFT + Weigh.OWN_PAIR
                if (best.size < KEPT || most - Cost.OMIT_DOUBLE > best[KEPT - 1].score) {
                    val text = index.word(rank)
                    val slips = cost.of(typed, text)
                    keep(Guess(text, rank, weight(rank, text, previous) - slips, slips, distance == 1, if (previous >= 0) pairs.lift(previous, rank) else 0f))
                }
            }

            // A missed space, or the space bar missed by a row: "couldyou", "couldbyou".
            for (cut in 1 until typed.length) {
                val left = typed.substring(0, cut)
                val a = index.rankOf(left)
                if (a !in 0 until SPLIT_RANK || (cut == 1 && left != "a" && left != "i")) continue
                for (skip in 0..1) {
                    if (skip == 1 && typed[cut] !in "cvbnm") continue
                    val right = typed.substring(cut + skip)
                    if (right.length < 2) continue
                    val b = index.rankOf(right)
                    if (b !in 0 until SPLIT_RANK || pairs.lift(a, b) <= 0f) continue
                    val text = (if (left == "i") "I" else left) + " " + right
                    val score = weight(a, left, previous) + weight(b, right, a) - Weigh.SPLIT
                    keep(Guess(text, maxOf(a, b), score, Weigh.SPLIT, near = true))
                }
            }

            val first = best.firstOrNull() ?: return Reading(best, null)
            val sure = typed.length >= MIN_SURE &&
                (first.near || typed.length >= SURE_TWO_SLIPS_FROM) &&
                first.cost <= MOST_COST &&
                !isPlural(typed, first.word) &&
                typed !in english.rare &&
                first.score - (1 - Weigh.TRUST) * first.lift > Weigh.AS_TYPED - longer(typed, first.word) &&
                (best.size < 2 || first.score - best[1].score > Weigh.OVER_NEXT)
            return Reading(best, first.word.takeIf { sure })
        }

        private const val MIN_SURE = 3
        private const val LONG_FROM = 5

        /**
         * A long word one mistake from a listed one is hardly a coincidence, so each letter past [LONG_FROM] asks
         * less of the guess. Not when only the ending or the beginning differs: that is more often another form of
         * the word ("reboots", "unlisted") than a slip.
         */
        private fun longer(typed: String, meant: String): Float {
            val shorter = minOf(typed.length, meant.length)
            var same = 0
            while (same < shorter && typed[same] == meant[same]) same++
            if (same >= shorter - 1 || typed.endsWith(meant) || meant.endsWith(typed)) return 0f
            return Weigh.PER_LETTER * (typed.length - LONG_FROM).coerceAtLeast(0)
        }

        /** "scoreboards" is not a slip for "scoreboard". */
        private fun isPlural(typed: String, word: String) = typed.length == word.length + 1 && typed.endsWith('s') && typed.startsWith(word)
    }
}
