// Generated from crates/hq-core/src/redact.rs. Do not edit. Regenerate with:
// HQ_WRITE_SHAPES=1 cargo test -p hq-core --test secret_shapes_generated

package example.hq.spike.ui.chat

internal object SecretShapes {
    val keys = listOf(
        Regex("""\bsk-[A-Za-z0-9][A-Za-z0-9_-]{15,}"""),
        Regex("""ghp_[A-Za-z0-9]{20,}"""),
        Regex("""gh[oprsu]_[A-Za-z0-9]{20,}"""),
        Regex("""AKIA[0-9A-Z]{16}"""),
        Regex("""github_pat_[A-Za-z0-9_]{22,}"""),
        Regex("""\bhq[cdlorsw]_[0-9a-f]{64}"""),
        Regex("""\b[sr]k_live_[A-Za-z0-9]{16,}"""),
        Regex("""\bAIza[0-9A-Za-z_-]{35}"""),
        Regex("""\bxox[abprs]-[A-Za-z0-9-]{10,}"""),
        Regex("""[0-9]{8,10}:[A-Za-z0-9_-]{35}"""),
        Regex("""\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"""),
        Regex("""\b[spr]k_(?:live|test)_[A-Za-z0-9]{16,}"""),
    )

    /** Three dot-separated runs. A match counts only when both outer runs hold a digit and a capital. */
    val botToken = Regex("""([A-Za-z0-9_-]{20,})\.([A-Za-z0-9_-]{6})\.([A-Za-z0-9_-]{20,})""")
}
