package example.hq.spike.bridge

/** The names a given key may be sealed under: the ones hq reads for OpenRouter, Anthropic and Google (`SetupProvider::env_name`). */
object GiftCredentials {
    val NAMES = setOf("OPENROUTER_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY")
}
