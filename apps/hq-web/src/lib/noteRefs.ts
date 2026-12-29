import { sanitizeVaultPath } from '~/store/vaultNoteStore'
import { t } from '~/strings'

const MAX_NOTE_REF_LENGTH = 300
// Characters a vault path never has but prose and shell snippets in backticks often do.
const NOT_A_PATH = /[\r\n\t`<>*?"|]/

function escapeAttr(text: string): string {
  return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')
}

function safeDecode(text: string): string {
  try {
    return decodeURIComponent(text)
  } catch {
    return text
  }
}

/**
 * The vault path a backticked chat reference points at, or null when it is just code.
 * Agents name notes as inline code (`Notebooks/Projects/Plan.md`) far more often than as
 * links, so a path-shaped `.md` reference is treated as one. It needs a folder in it: a bare
 * `README.md` is nearly always talking about a repo file, not a note.
 */
export function noteRefFromCode(text: string | null | undefined): string | null {
  if (!text || text !== text.trim() || text.length > MAX_NOTE_REF_LENGTH) return null
  if (NOT_A_PATH.test(text) || !text.includes('/') || !/\.md$/i.test(text)) return null
  return sanitizeVaultPath(text)
}

/**
 * The vault path a markdown link points at, or null when it is an ordinary link.
 * Handles `vault:` and `note:` links, `/api/note?path=` links and relative `.md` links,
 * including the percent-encoded form a path with spaces takes and a trailing `#heading`.
 */
export function vaultLinkTarget(href: string | null | undefined): string | null {
  if (!href) return null
  const h = href.trim()
  if (h.startsWith('/api/note')) return sanitizeVaultPath(h)
  const withoutFragment = h.split('#')[0]
  const isScheme = /^(vault|note):/i.test(withoutFragment)
  const isMarkdownFile = !h.includes('://') && /\.md$/i.test(withoutFragment)
  if (!isScheme && !isMarkdownFile) return null
  return sanitizeVaultPath(safeDecode(withoutFragment))
}

const EXTERNAL_HREF = /^(https?|mailto|tel|blob|data|javascript):|^\/\//i
const FILE_EXTENSION = /\.[A-Za-z0-9]{1,8}$/
const VAULT_ASSET_ROUTE = '/api/vault-asset'
const EXPORTS_SEGMENT = '/Exports/'

/**
 * The vault path of a non-note file a link names, or null for an ordinary link. A model often
 * links the file it just made with a bare path, `sandbox:` or `file:` address. Left alone those
 * resolve against the app's own address and land on a page that is not there, so the chat opens
 * them as a download instead.
 */
export function vaultFileLinkTarget(href: string | null | undefined): string | null {
  if (!href) return null
  const h = href.trim()
  if (!h || h.startsWith('#') || EXTERNAL_HREF.test(h)) return null
  if (h.startsWith(VAULT_ASSET_ROUTE)) return sanitizeVaultPath(new URLSearchParams(h.split('?')[1] ?? '').get('path'))
  if (h.startsWith('/api/')) return null
  const bare = safeDecode(h.replace(/^(sandbox|file|vault|note):(\/\/)?/i, '').split(/[?#]/)[0])
  if (!FILE_EXTENSION.test(bare) || /\.md$/i.test(bare)) return null
  const exportsAt = bare.indexOf(EXPORTS_SEGMENT)
  const relative = exportsAt >= 0 ? bare.slice(exportsAt + 1) : bare.replace(/^\/+/, '')
  return sanitizeVaultPath(relative)
}

const VAULT_SCHEME = /^(?:vault|note|sandbox|file):\/*/i
const FILE_PAGE_EXTENSIONS = /\.(?:pdf|png|jpe?g|gif|webp|svg|docx|xlsx|xls|pptx|csv|txt|json)$/i

/** True for a vault file HQ's own Vault page can show, so a link to it opens there and is not downloaded. */
export function hasFilePage(path: string): boolean {
  return FILE_PAGE_EXTENSIONS.test(path)
}

/**
 * The attributes for a chat link written as `vault:` (or `note:`, `sandbox:`, `file:`), or null for any
 * other link. The sanitiser drops an address with a scheme it does not know, which left such a link
 * looking right and doing nothing. So the path goes in a data attribute, which the click handler reads,
 * and the address is the file's own Vault page.
 */
export function vaultAnchorAttrs(href: string | null | undefined): string | null {
  const h = href?.trim() ?? ''
  if (!VAULT_SCHEME.test(h)) return null
  const file = vaultFileLinkTarget(h)
  const path = file ?? vaultLinkTarget(h.replace(VAULT_SCHEME, 'vault:'))
  if (!path) return null
  const page = `/notes/${path.split('/').map(encodeURIComponent).join('/')}`
  return `href="${escapeAttr(page)}" data-vault-${file ? 'file' : 'note'}="${escapeAttr(path)}"`
}

const VAULT_FILE_ROOTS = /^(?:Exports|Notebooks|Inbox|_attachments)\//
const EXPLICIT_VAULT_PREFIX = /^(?:sandbox:|file:|vault:|note:|\/api\/vault-asset\?)/i

/**
 * The vault path a backticked non-note file reference points at (for example `Exports/x.xlsx`
 * or `Notebooks/Report.html`), or null when it is ordinary inline code such as a repo path.
 */
export function fileRefFromCode(text: string | null | undefined): string | null {
  if (!text || text !== text.trim() || text.length > MAX_NOTE_REF_LENGTH) return null
  if (NOT_A_PATH.test(text) || !text.includes('/')) return null
  const target = vaultFileLinkTarget(text)
  if (!target) return null
  if (VAULT_FILE_ROOTS.test(target) || EXPLICIT_VAULT_PREFIX.test(text)) return target
  return null
}

/** Inline code as HTML: a tappable note or file chip when it names a vault path, plain `<code>` otherwise. */
export function codespanHtml(text: string): string {
  const escaped = escapeAttr(text)
  const note = noteRefFromCode(text)
  if (note) {
    const path = escapeAttr(note)
    return `<code class="md-note-ref" role="button" tabindex="0" data-vault-note="${path}" title="Open note" aria-label="Open note ${path}">${escaped}</code>`
  }
  const file = fileRefFromCode(text)
  if (file) {
    const path = escapeAttr(file)
    const label = escapeAttr(t('chat_file_chip_open'))
    return `<code class="md-note-ref md-file-ref" role="button" tabindex="0" data-vault-file="${path}" title="${label}" aria-label="${label} ${path}">${escaped}</code>`
  }
  return `<code>${escaped}</code>`
}
