package example.hq.spike.ui.firstrun

import example.hq.spike.R
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class RestoreSecretTest {
    private fun flag(kind: SecretKind) = RestoreLogic.args("lib", "a.hqbak", "out", "sec", kind)[5]

    @Test fun eachKindNamesItsOwnFlagAndOnlyFiles() {
        assertEquals("--phrase-file", flag(SecretKind.Words))
        assertEquals("--key-file", flag(SecretKind.KeyFile))
        assertEquals("--passphrase-file", flag(SecretKind.Passphrase))
        assertEquals(listOf("lib", "restore", "a.hqbak", "--into", "out", "--phrase-file", "sec"), RestoreLogic.args("lib", "a.hqbak", "out", "sec", SecretKind.Words))
    }

    @Test fun wrongWordsAreToldApartFromEverythingElse() {
        assertEquals(RestoreFailure.Sentence(R.string.restore_wrong_words), RestoreLogic.failureFor(3, SecretKind.Words, "x"))
        assertEquals(RestoreFailure.Sentence(R.string.restore_wrong_secret), RestoreLogic.failureFor(3, SecretKind.Passphrase, "x"))
        assertEquals(RestoreFailure.Sentence(R.string.restore_wrong_secret), RestoreLogic.failureFor(3, SecretKind.KeyFile, "x"))
        assertEquals(RestoreFailure.Reason("word 4 is not on the list"), RestoreLogic.failureFor(1, SecretKind.Words, "word 4 is not on the list"))
        assertEquals(RestoreFailure.Reason("boom"), RestoreLogic.failureFor(2, SecretKind.Passphrase, "boom"))
    }

    @Test fun wordsNeedNothingButText() {
        assertEquals(RestoreProblem.None, RestoreLogic.problemFor(SecretKind.Words, "a b", keyChosen = false))
        assertEquals(RestoreProblem.NeedsWords, RestoreLogic.problemFor(SecretKind.Words, "  ", keyChosen = true))
    }

    @Test fun passphraseKeepsItsLengthRuleAndKeyFileNeedsAFile() {
        assertEquals(RestoreProblem.PassphraseShort, RestoreLogic.problemFor(SecretKind.Passphrase, "short", keyChosen = false))
        assertEquals(RestoreProblem.None, RestoreLogic.problemFor(SecretKind.Passphrase, "long enough here", keyChosen = false))
        assertEquals(RestoreProblem.NeedsKey, RestoreLogic.problemFor(SecretKind.KeyFile, "", keyChosen = false))
        assertEquals(RestoreProblem.None, RestoreLogic.problemFor(SecretKind.KeyFile, "", keyChosen = true))
    }

    @Test fun theWordsFileIsOneLineWhateverWasPasted() {
        assertEquals("one two three\n", RestoreLogic.wordsFileText("  one\ntwo   three \n"))
    }

    @get:Rule val tmp = TemporaryFolder()

    @Test fun theSecretIsZeroedWithoutBeingTruncated() {
        val secret = tmp.newFile("secret").also { it.writeText("seven words here\n") }
        val length = secret.length()
        RestoreLogic.zeroInPlace(secret)
        assertEquals(length, secret.length())
        assertEquals(List(length.toInt()) { 0.toByte() }, secret.readBytes().toList())
    }

    @Test fun wordsAreChosenFirst() {
        assertEquals(SecretKind.Words, SecretKind.entries.first())
        assertEquals(SecretKind.Words, FirstRunUi(step = null).secretKind)
    }
}
