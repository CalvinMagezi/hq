// The paste guard: spots something shaped like a credential in the text about to be sent. Mirrors
// `SecretGuard.kt` on Android (keep the two lists in step) and, loosely, `hq_core::redact` on the server.
// It looks only at this text, on this device; nothing it finds is sent anywhere.

export interface SecretFinding {
  /** Which shape matched, for the banner: never the secret itself. */
  kind: 'api_key' | 'token' | 'private_key' | 'assignment' | 'high_entropy'
  start: number
  end: number
}

const PREFIXED: RegExp[] = [
  /\bsk-[A-Za-z0-9_-]{20,}/,
  /\b[spr]k_(?:live|test)_[A-Za-z0-9]{16,}/,
  /\bgh[pousr]_[A-Za-z0-9]{30,}/,
  /\bgithub_pat_[A-Za-z0-9_]{30,}/,
  /\bxox[abprs]-[A-Za-z0-9-]{10,}/,
  /\bAKIA[0-9A-Z]{16}\b/,
  /\bAIza[0-9A-Za-z_-]{35}\b/,
]
const JWT = /\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/
/** The whole PEM block, or the header and its base64 lines when the paste was cut before the END line. */
const PRIVATE_KEY = /-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----|(?:\r?\n[A-Za-z0-9+/=]+)*)/
const ASSIGNMENT = /\b[A-Z0-9_]*(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD)\b["']?\s*[:=]\s*["']?([^\s"']{8,})/gi
/** A value after `KEY=` must look like a credential, so `token: expired` and `max_tokens: 4096` pass. */
const ASSIGNED_VALUE_MIN = 12
/** A bare token this long, made only of key characters, mixing cases and digits. */
const BARE_TOKEN = /[A-Za-z0-9_+/=-]{32,}/g
const BARE_TOKEN_MIN_ENTROPY = 3.5
/** The pieces of a long hyphenated name (`Topics-Design-and-Build-Spec-2026-12-04`): a plain or capitalised word, or a short number such as `2026` or `Q3`. */
const NAME_WORD = /^[A-Z]?[a-z]+$/
const NAME_NUMBER = /^[A-Za-z]?\d{1,4}$/
const NAME_JOINERS = /[-_/+=]+/

function mixesLettersAndDigits(value: string): boolean {
  return /\d/.test(value) && /[A-Za-z]/.test(value)
}

function entropy(value: string): number {
  const counts = new Map<string, number>()
  for (const ch of value) counts.set(ch, (counts.get(ch) ?? 0) + 1)
  let bits = 0
  for (const n of counts.values()) bits -= (n / value.length) * Math.log2(n / value.length)
  return bits
}

/** A note title or file name written with hyphens: at least three real words and nothing else in it that is not a word or a short number. */
function looksLikeName(value: string): boolean {
  const parts = value.split(NAME_JOINERS).filter((p) => p.length > 0)
  const words = parts.filter((p) => p.length >= 3 && NAME_WORD.test(p)).length
  return words >= 3 && parts.every((p) => NAME_WORD.test(p) || NAME_NUMBER.test(p))
}

function looksRandom(value: string): boolean {
  return /[a-z]/.test(value) && /[A-Z]/.test(value) && /\d/.test(value) && entropy(value) >= BARE_TOKEN_MIN_ENTROPY
}

/** True when the match sits inside a URL or a file path, where long mixed-case runs are ordinary. */
function insideAddress(text: string, start: number, end: number): boolean {
  const before = text.slice(Math.max(0, start - 1), start)
  const after = text.slice(end, end + 2)
  // A trailing dot ends a sentence unless an identifier character follows it (`host.example`, `key.pem`).
  const dotContinues = after[0] === '.' && /[A-Za-z0-9]/.test(after[1] ?? '')
  return before === '.' || dotContinues || text.slice(Math.max(0, start - 3), start) === '://'
}

function globally(re: RegExp): RegExp {
  return new RegExp(re.source, re.flags.includes('g') ? re.flags : `${re.flags}g`)
}

/** Every credential-shaped piece of `text`, in order, with overlapping spans merged. */
export function findAllSecrets(text: string): SecretFinding[] {
  const found: SecretFinding[] = []
  for (const re of PREFIXED) {
    for (const m of text.matchAll(globally(re))) found.push({ kind: 'api_key', start: m.index, end: m.index + m[0].length })
  }
  for (const m of text.matchAll(globally(JWT))) found.push({ kind: 'token', start: m.index, end: m.index + m[0].length })
  for (const m of text.matchAll(globally(PRIVATE_KEY))) {
    found.push({ kind: 'private_key', start: m.index, end: m.index + m[0].length })
  }
  for (const m of text.matchAll(ASSIGNMENT)) {
    const value = m[1]
    if (value.length >= ASSIGNED_VALUE_MIN && mixesLettersAndDigits(value)) {
      const start = m.index + m[0].length - value.length
      found.push({ kind: 'assignment', start, end: start + value.length })
    }
  }
  for (const m of text.matchAll(BARE_TOKEN)) {
    const end = m.index + m[0].length
    const overlapsNamed = found.some((f) => m.index < f.end && f.start < end)
    if (looksRandom(m[0]) && !looksLikeName(m[0]) && !overlapsNamed && !insideAddress(text, m.index, end)) {
      found.push({ kind: 'high_entropy', start: m.index, end })
    }
  }
  found.sort((a, b) => a.start - b.start || b.end - a.end)
  const merged: SecretFinding[] = []
  for (const f of found) {
    const last = merged[merged.length - 1]
    if (last && f.start < last.end) last.end = Math.max(last.end, f.end)
    else merged.push({ ...f })
  }
  return merged
}

/** The first credential-shaped piece of `text`, or null. Ordinary prose, ids, hashes and paths pass. */
export function findSecret(text: string): SecretFinding | null {
  return findAllSecrets(text)[0] ?? null
}

/** The text with the found secret taken out, so the rest of the message can still be sent. */
export function withoutSecret(text: string, found: SecretFinding, placeholder: string): string {
  return text.slice(0, found.start) + placeholder + text.slice(found.end)
}

/** The text with every secret taken out, last first so earlier offsets stay valid. */
export function withoutSecrets(text: string, placeholder: string): string {
  return findAllSecrets(text)
    .reverse()
    .reduce((out, f) => withoutSecret(out, f, placeholder), text)
}

/** The draft after "Ask HQ for a secret card": secrets removed, the request added once. */
export function withCardRequest(text: string, placeholder: string, request: string): string {
  const cleaned = withoutSecrets(text, placeholder)
  return cleaned.includes(request) ? cleaned : `${cleaned}\n\n${request}`
}
