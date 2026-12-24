package example.hq.spike.ui.notes

import example.hq.spike.data.HqUnavailable

/**
 * What a screen shows once it was read again: the fresh answer, or, when HQ did not answer this time, what is already on the
 * screen. A blip of the network never takes away slides, comments or a sheet someone is in the middle of.
 */
internal fun <T> keepShown(shown: Result<T>?, fresh: Result<T>): Result<T> = if (fresh.isFailure && shown?.isSuccess == true) shown else fresh

/** Why an edit did not go through: [offline] when HQ was never reached, else HQ's own sentence, else [refused]. */
internal fun editProblem(e: Throwable, offline: String, refused: String): String {
    val hq = e as? HqUnavailable ?: return refused
    return if (VaultRules.isOffline(hq.status)) offline else hq.serverMessage ?: refused
}
