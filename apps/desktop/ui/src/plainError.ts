// Words for an error the shell or the system hands back, so no window shows "(os error 2)".
// The Rust side does the same for what it sends (crates/hq-desktop/src/plain.rs); this catches
// the rest, such as an error from a command that does not go through it.

const KNOWN: ReadonlyArray<readonly [string, string]> = [
  ['No such file or directory', 'a file or folder HQ needs is not there'],
  ['Permission denied', 'this Mac did not give HQ permission for that file or folder'],
  ['Operation not permitted', 'macOS did not allow that. Check System Settings, Privacy and Security'],
  ['No space left on device', "this Mac's disk is full. Free some space and try again"],
  ['Too many open files', 'this Mac has too many files open. Close some apps and try again'],
  ['Address already in use', 'another program is already using that port'],
  ['Connection refused', 'nothing is listening there'],
  ['Connection reset by peer', 'the connection dropped'],
  ['Operation timed out', 'no answer came in time'],
  ['Network is unreachable', 'this Mac is not on a network right now'],
  ['Broken pipe', 'the other side closed the connection'],
]

const HOST_DOWN = 'The terminal host is not answering. Use Start it in the sidebar, or open the app again.'
const FALLBACK = 'That did not work. Try again in a moment.'

/** Replaces raw operating-system errors inside `raw` with plain words. */
export function plainWords(raw: string): string {
  if (raw.includes('host unreachable')) return HOST_DOWN
  let out = raw
  for (const [text, plain] of KNOWN) out = out.replace(new RegExp(`${text} \\(os error \\d+\\)`, 'g'), plain)
  return out.replace(/ \(os error \d+\)/g, '')
}

/** What to show for anything a call rejected with. Never empty, never `[object Object]`. */
export function plainError(e: unknown): string {
  const raw = typeof e === 'string' ? e : e instanceof Error ? e.message : ''
  const said = plainWords(raw).trim()
  return said === '' || said === '[object Object]' ? FALLBACK : said
}

/** `plainError` standing on its own line: it starts with a capital, whatever part of HQ worded it. */
export function errorLine(e: unknown): string {
  const said = plainError(e)
  return said.charAt(0).toUpperCase() + said.slice(1)
}
