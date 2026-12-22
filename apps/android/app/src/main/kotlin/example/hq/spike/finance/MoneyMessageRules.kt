package example.hq.spike.finance

/**
 * Whether a text looks like an MTN MoMo or Airtel Money Uganda transaction message: a UGX amount
 * together with transaction wording. Plain text that only mentions a price does not match. Pure,
 * with no Android imports, and it never reads or stores anything.
 */
object MoneyMessageRules {
    private val UGX_AMOUNT =
        Regex("(?i)(?:\\bUGX\\s*\\d[\\d,]*(?:\\.\\d+)?|\\d[\\d,]*(?:\\.\\d+)?\\s*UGX\\b)")

    private val TRANSACTION_WORDING = Regex(
        "(?i)(" +
            "\\byou have\\s+(?:sent|paid|received|withdrawn|withdrew|cashed\\s+out|bought|purchased)\\b" +
            "|\\brequested a withdrawal\\b" +
            "|\\b(?:cash\\s*out|cash-out|cashout)\\b" +
            "|\\bwithdraw(?:al|n|s|ing)?\\b|\\bwithdrew\\b" +
            "|\\bbalance\\b" +
            "|\\bbal\\b" +
            "|\\btid\\b\\s*:?\\s*\\d+\\b" +
            "|\\b(?:transaction\\s+id|txn\\s+id|id)\\s*:?\\s*\\d{6,}\\b" +
            "|\\bfrom your mobile money account\\b" +
            "|\\bto repay\\b" +
            ")",
    )

    fun looksLikeMoneyMessage(text: String): Boolean {
        val body = text.trim()
        if (body.isEmpty()) return false
        return UGX_AMOUNT.containsMatchIn(body) && TRANSACTION_WORDING.containsMatchIn(body)
    }
}
