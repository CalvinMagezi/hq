package example.hq.spike.bridge

/** The names a given key may be sealed under: the ones hq reads for OpenRouter, Anthropic and Google (`SetupProvider::env_name`). */
object GiftCredentials {
    val NAMES = setOf("OPENROUTER_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY")
}

/** The one name a Copilot sign-in is sealed under: hq's Copilot backends read it (`COPILOT_GITHUB_TOKEN`). */
object CopilotCredentials {
    const val NAME = "COPILOT_GITHUB_TOKEN"
    const val NOT_SEALED = "The sign-in worked, but this phone could not keep it safe, so it was not kept."
    const val NOT_SEALED_NEXT = "Start again. If it keeps happening, restart the phone."
}
