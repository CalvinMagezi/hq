package example.hq.spike.ui.usage

import org.json.JSONObject

/** A fixed top-bar chip for checking against the design with no hq: `--es balance copilot`, `openrouter`, `budget`, `exceeded` or `none`. */
fun balanceFixture(name: String?): BalanceChip? = when (name) {
    "copilot" -> BalanceChip("Copilot 912 left", "GitHub Copilot credits: 912 of 1.5k left, 8/h over 6h", ChipTarget.AiService)
    "openrouter" -> BalanceChip("OpenRouter \$4.20 left", "OpenRouter: \$4.20 left", ChipTarget.AiService)
    "today" -> BalanceChip("DeepSeek \$0.42 today", "DeepSeek: \$0.42 today", ChipTarget.AiService)
    "budget" -> BalanceChip("all 85%", "Budget all: \$4.25 of \$5.00 daily", ChipTarget.Spending, ChipTone.Warning)
    "exceeded" -> BalanceChip("all 120%", "Budget all: \$6.00 of \$5.00 daily", ChipTarget.Spending, ChipTone.Exceeded)
    else -> null
}

/** The Chat head's usage line for the same names, plus `local`: the six states of the design board need no server to check. */
fun lineFixture(name: String?): UsageLine? = when (name) {
    "copilot" -> UsageLine("Copilot 912 left", LineTone.Good, ChipTarget.AiService)
    "openrouter" -> UsageLine("OpenRouter \$12.40 left", LineTone.Good, ChipTarget.AiService)
    "today" -> UsageLine("DeepSeek \$0.42 today", LineTone.Good, ChipTarget.AiService)
    "budget" -> UsageLine("OpenRouter \$0.75 left today", LineTone.Warn, ChipTarget.Spending)
    "exceeded" -> UsageLine("OpenRouter limit reached", LineTone.Danger, ChipTarget.Spending)
    "local" -> UsageLine("This phone · no cost", LineTone.Good, ChipTarget.AiService)
    else -> null
}

private const val SECONDS_PER_DAY = 86_400L

/** What the usage routes would answer for the same names, so the usage sheet can be checked against the board with no hq. */
fun snapshotFixture(name: String?, nowSeconds: Long = System.currentTimeMillis() / 1000): UsageSnapshot? {
    if (lineFixture(name) == null) return null
    fun backend(id: String, host: String, model: String) =
        """{"name":"$id","enabled":true,"primary":true,"endpoint_host":"$host","kind":"openai-compatible","model":"$model"}"""
    fun settings(entry: String, model: String, local: Boolean = false) =
        JSONObject("""{"model":{"active":"$model","local_only":$local},"backends":{"configured":true,"entries":[$entry]}}""")
    fun row(id: String, status: String, provider: String, ledger: String = """{"today":0,"week":0,"month":0}""") =
        JSONObject("""{"backends":[{"backend":"$id","status":"$status","provider":$provider,"ledger":$ledger}]}""")
    val midnight = (nowSeconds / SECONDS_PER_DAY + 1) * SECONDS_PER_DAY
    fun day(spent: Double, pct: Int, state: String) =
        JSONObject("""{"budgets":[{"scope":"global","period":"day","limit_usd":5,"spent_usd":$spent,"pct":$pct,"state":"$state","resets_at":$midnight}]}""")
    val router = backend("openrouter", "openrouter.ai", "Claude Sonnet")
    val rich = """{"balance":{"amount":12.40,"currency":"USD"},"spend":{"today":0.84,"week":4.10,"month":11.60}}"""
    return when (name) {
        "openrouter" -> UsageSnapshot(settings(router, "Claude Sonnet"), row("openrouter", "ok", rich), null, day(0.84, 17, "ok"))
        "budget" -> UsageSnapshot(settings(router, "Claude Sonnet"), row("openrouter", "ok", rich), null, day(4.25, 85, "warning"))
        "exceeded" -> UsageSnapshot(settings(router, "Claude Sonnet"), row("openrouter", "ok", rich), null, day(6.0, 120, "exceeded"))
        "today" -> UsageSnapshot(
            settings(backend("deepseek", "api.deepseek.com", "deepseek-chat"), "deepseek-chat"),
            row("deepseek", "ledger_only", "null", """{"today":0.42,"week":1.9,"month":6.3}"""), null, null,
        )
        "local" -> UsageSnapshot(settings(backend("ollama", "localhost:11434", "llama3"), "llama3", local = true), null, null, null)
        else -> UsageSnapshot(
            settings(router, "Claude Sonnet"), null,
            JSONObject("""{"active":true,"quota":{"remaining":912,"entitlement":1500},"burn":{"windows":[]}}"""), null,
        )
    }
}
