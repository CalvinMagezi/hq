package online.agenthq.keys

/**
 * Whether copied text looks like something that must never be kept: a password, a one-time code or PIN, a key,
 * a card number or a recovery phrase. It errs towards yes, since a clip left out costs one more copy and a
 * secret kept is a leak. It cannot catch everything: a password made of ordinary words looks like any sentence.
 */
internal fun looksSecret(text: String): Boolean {
    val t = text.trim()
    if (t.isEmpty()) return false
    return CODE.matches(t) || KEY.containsMatchIn(t) || namesASecret(t) || hasCardNumber(t) ||
        isRecoveryPhrase(t) || (t.none(Char::isWhitespace) && looksGenerated(t))
}

// 3 to 8 digits, perhaps grouped or behind a short prefix ("482913", "482 913", "G-482913"). Phone numbers
// have nine or more, so they are kept.
private val CODE = Regex("""([A-Za-z]{1,3}-)?\d([ -]?\d){2,7}""")

private val KEY = Regex(
    """\b(sk-[A-Za-z0-9_-]{8,}|[spr]k_(live|test)_\w+|gh[pousr]_\w{16,}|github_pat_\w+|xox[abprs]-[\w-]+|""" +
        """AKIA[0-9A-Z]{16}|AIza[\w-]{20,}|ya29\.[\w-]+|eyJ[\w-]+\.[\w-]+\.[\w-]+)|""" +
        """-----BEGIN [A-Z ]*PRIVATE KEY|\b[Bb]earer\s+[\w.~+/-]{12,}|hqpair://|://[^/\s:@]+:[^/\s@]+@|""" +
        """[?&#](access_token|token|key|secret|password|code|otp|sig|signature)=""",
)

private val SECRET_WORD = Regex(
    """(?i)\b(otp|pin|cvv|cvc|code|passcode|password|passwd|pwd|secret|token|api[ _-]?key|recovery|one[ -]time|verification)\b""",
)
// A message that names a secret and then carries one: digits, or "password: something".
private val CARRIES = Regex("""(?i)\d([ -]?\d){3,}|\b(otp|pin|cvv|cvc|passcode|password|passwd|pwd|secret|token|key)\s*([:=]|\bis\b)\s*\S""")

private fun namesASecret(t: String) = SECRET_WORD.containsMatchIn(t) && CARRIES.containsMatchIn(t)

private val DIGIT_RUN = Regex("""\d([ -]?\d){12,18}""")

private fun hasCardNumber(t: String) = DIGIT_RUN.findAll(t).any { match ->
    val digits = match.value.filter(Char::isDigit)
    digits.length in 13..19 && luhn(digits)
}

private fun luhn(digits: String): Boolean {
    var sum = 0
    for ((i, c) in digits.reversed().withIndex()) {
        var d = c - '0'
        if (i % 2 == 1) d = if (d > 4) d * 2 - 9 else d * 2
        sum += d
    }
    return sum % 10 == 0
}

private val PHRASE = Regex("""[a-z]{3,8}([ \n]+[a-z]{3,8}){11,}""")

private fun isRecoveryPhrase(t: String): Boolean =
    PHRASE.matches(t) && t.split(' ', '\n').count { it.isNotEmpty() } in setOf(12, 15, 18, 21, 24)

private val WEB_OR_MAIL = Regex("""(?i)(https?://|www\.)\S+|[\w.+-]+@[\w-]+(\.[\w-]+)+|[\w-]+(\.[\w-]+)*\.[a-z]{2,}(/\S*)?""")
private val PHONE = Regex("""\+?[\d().-]+""")
private const val PASSWORD_MARKS = "!@#$%^&*~+=?|<>{}[]\\"

/** One unbroken run that reads like a password or a token and not like a word, a number or an address. */
private fun looksGenerated(t: String): Boolean {
    if (t.length < 8 || WEB_OR_MAIL.matches(t) || PHONE.matches(t)) return false
    val letters = t.any(Char::isLetter)
    val digits = t.any(Char::isDigit)
    val marks = t.any { it in PASSWORD_MARKS }
    return (letters && digits) || (letters && marks) || (digits && marks && t.length >= 10)
}
