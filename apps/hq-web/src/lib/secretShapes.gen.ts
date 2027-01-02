// Generated from crates/hq-core/src/redact.rs. Do not edit. Regenerate with:
// HQ_WRITE_SHAPES=1 cargo test -p hq-core --test secret_shapes_generated

export const KEY_SHAPES: RegExp[] = [
  /\bsk-[A-Za-z0-9][A-Za-z0-9_-]{15,}/,
  /ghp_[A-Za-z0-9]{20,}/,
  /gh[oprsu]_[A-Za-z0-9]{20,}/,
  /A[KS]IA[0-9A-Z]{16}/,
  /github_pat_[A-Za-z0-9_]{22,}/,
  /\bhq(?:[cdlorsw]_|x_[0-9a-f]{12}_)[0-9a-f]{64}/,
  /\b[sr]k_live_[A-Za-z0-9]{16,}/,
  /\bAIza[0-9A-Za-z_-]{35}/,
  /\bxox[abprs]-[A-Za-z0-9-]{10,}/,
  /[0-9]{8,10}:[A-Za-z0-9_-]{35}/,
  /\bglpat-[A-Za-z0-9_-]{20,}/,
  /\bhf_[A-Za-z0-9]{30,}/,
  /\bnpm_[A-Za-z0-9]{36}/,
  /\bya29\.[A-Za-z0-9_-]{20,}/,
  /\bGOCSPX-[A-Za-z0-9_-]{20,}/,
  /\bgsk_[A-Za-z0-9]{40,}/,
  /\bxai-[A-Za-z0-9]{40,}/,
  /\bpplx-[A-Za-z0-9]{40,}/,
  /\btskey-[a-z]+-[A-Za-z0-9]{8,}(?:-[A-Za-z0-9]+)?/,
  /\bsbp_[0-9a-f]{40}/,
  /\bsb_secret_[A-Za-z0-9_-]{20,}/,
  /\bwhsec_[A-Za-z0-9+=]{24,}/,
  /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/,
  /\b[spr]k_(?:live|test)_[A-Za-z0-9]{16,}/,
]

/** Three dot-separated runs. A match counts only when both outer runs hold a digit and a capital. */
export const BOT_TOKEN_SHAPE = /([A-Za-z0-9_-]{20,})\.([A-Za-z0-9_-]{6})\.([A-Za-z0-9_-]{20,})/
