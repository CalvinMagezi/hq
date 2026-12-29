import { useEffect, useMemo, useState, useRef } from 'react'
import { marked } from 'marked'
import DOMPurify from 'dompurify'
import { ChevronRight } from 'lucide-react'
import { t, tn } from '~/strings'
import { SelectionToolbar } from './SelectionToolbar'
import { Sheet } from './ui/Sheet'
import { toastNotice } from '~/lib/toast'
import { useHQStore } from '~/store/hqStore'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import { blockRemoteImages } from '~/lib/remoteImages'
import { chartSlot, fillChartSlots } from '~/lib/chartSlots'
import { commentMarker, foldComments, isCommentLang } from '~/lib/commentView'
import { parseChart, parseMermaidPie, renderChartHtml } from '~/lib/chart'
import { codespanHtml, hasFilePage, vaultAnchorAttrs, vaultFileLinkTarget, vaultLinkTarget } from '~/lib/noteRefs'
import { wikilinkExtension } from '~/lib/wikilinks'
import { isHtmlPath } from '~/lib/htmlDashboard'
import { downloadVaultFile, vaultFileExists } from '~/lib/vaultApi'
import { chipIdsInHtml, shortId } from '~/lib/idChips'
import { highlightCode, highlighterIfLoaded, loadHighlighter } from '~/lib/highlighter'

function escapeHtml(text: string) {
    return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

// Marked's renderers are registered once, when this file loads, so a reply draws on its first render.
// Code is coloured when the highlighter has loaded; until then it is plain and marked as waiting.
let markedReady = false
const PENDING_COLOUR = 'data-colour-pending'

// `[[Note]]` links are read by a marked extension, so one inside a code block or a code span
// stays the code it is. Registered once, before the first render.
marked.use({ extensions: [wikilinkExtension] })
configureMarked()
markedReady = true

// A reply that did not change draws the same every time, and each one was read and cleaned again on every
// return to the chat (twice per message: the first paint, then the effect). The newest ones are kept.
const drawn = new Map<string, string>()
const DRAWN_MAX_CHARS = 2_000_000
let drawnChars = 0

/** `keep` is false for a reply still being written: each of its states is drawn once, and keeping them pushed out the saved ones. */
function renderHtml(markdown: string, chipIds = false, keep = true): string {
    const key = `${chipIds ? 1 : 0}${markdown}`
    const kept = drawn.get(key)
    if (kept !== undefined) {
        // Read again, so it is the last to go.
        drawn.delete(key)
        drawn.set(key, kept)
        return kept
    }
    const html = drawHtml(markdown, chipIds)
    // Code still waiting for its colours is drawn again once they can be had.
    const size = key.length + html.length
    if (keep && !html.includes(PENDING_COLOUR) && size < DRAWN_MAX_CHARS / 4) {
        drawn.set(key, html)
        drawnChars += size
        for (const [oldKey, oldHtml] of drawn) {
            if (drawnChars <= DRAWN_MAX_CHARS) break
            drawn.delete(oldKey)
            drawnChars -= oldKey.length + oldHtml.length
        }
    }
    return html
}

function drawHtml(markdown: string, chipIds: boolean): string {
    const raw = marked.parse(markdown, { async: false }) as string
    const sanitized = DOMPurify.sanitize(raw, { USE_PROFILES: { html: true }, ADD_ATTR: ['data-copy-text', 'data-vault-note', 'data-vault-file', 'data-chart-slot', 'data-table-copy', 'data-table-expand'] })
    const html = fillChartSlots(blockRemoteImages(sanitized))
    // A chat reply's long session and task ids become short chips; a note keeps its text exactly.
    return chipIds ? chipIdsInHtml(html, (id) => t('id_chip_label', { id })) : html
}

/** A chat reply's first paint. An empty bubble would collapse the chat and throw the reader's place away. */
function firstHtml(content: string, bare: boolean | undefined, live: boolean | undefined): string {
    if (!bare || !markedReady) return ''
    try {
        return renderHtml(content || '', true, !live)
    } catch {
        return ''
    }
}


function configureMarked() {
    marked.use({
        // Review comments (hqmd `comment` blocks) are not drawn as code: a run of them folds into one small marker.
        hooks: {
            processAllTokens(tokens: any) {
                const folded = foldComments(tokens as any[])
                tokens.splice(0, tokens.length, ...folded)
                return tokens
            },
        },
        renderer: {
            code(token: any) {
                if (isCommentLang(token.lang)) return commentMarker(token.hqOpen ?? 0, tn('suite_comment_marker', token.hqComments ?? 1))
                let langLabel = escapeHtml(token.lang || '')
                if (token.lang === 'chart') {
                    const chart = parseChart(token.text)
                    if (chart.ok) return chartSlot(renderChartHtml(chart.spec))
                    // The words say why, and the data stays visible as written.
                    langLabel = escapeHtml(t('chat_chart_fail', { reason: chart.reason }))
                }
                if (token.lang === 'mermaid') {
                    const pie = parseMermaidPie(token.text)
                    if (pie.ok) return chartSlot(renderChartHtml(pie.spec))
                }
                const coloured = highlightCode(token.text, token.lang || 'text')
                const highlighted = coloured ?? `<pre><code>${escapeHtml(token.text)}</code></pre>`
                // Not coloured yet only because the highlighter is still on its way: the viewer draws the block again then.
                const waiting = coloured === null && !highlighterIfLoaded() ? ` ${PENDING_COLOUR}` : ''
                return `<div class="code-block-wrapper"${waiting}>${langLabel ? `<div class="code-block-header">${langLabel}</div>` : ''}<button class="code-copy-btn" data-copy-text="${encodeURIComponent(token.text)}">${escapeHtml(t('chat_copy'))}</button>${highlighted}</div>`
            },
            checkbox(token: any) {
                return `<input type="checkbox" disabled${token.checked ? ' checked' : ''} aria-label="${escapeHtml(t(token.checked ? 'note_box_ticked' : 'note_box_empty'))}"> `
            },
            // A backticked vault path opens the note, the way agents most often name one in chat.
            codespan(token: any) {
                return codespanHtml(token.text)
            },
            // Inline tokens go back through the parser, so **bold** and `code` inside them render.
            heading(this: any, token: any) {
                return `<h${token.depth} class="md-heading md-h${token.depth}">${this.parser.parseInline(token.tokens)}</h${token.depth}>`
            },
            blockquote(this: any, token: any) {
                return `<blockquote class="md-blockquote">${this.parser.parse(token.tokens)}</blockquote>`
            },
            link(this: any, token: any) {
                const vault = vaultAnchorAttrs(token.href)
                if (vault) return `<a ${vault} class="md-link">${this.parser.parseInline(token.tokens)}</a>`
                return `<a href="${token.href}" class="md-link" target="_blank" rel="noopener noreferrer">${this.parser.parseInline(token.tokens)}</a>`
            },
            table(this: any, token: any) {
                return tableBlock(token, (tokens: any) => this.parser.parseInline(tokens))
            }
        }
    })
}

/** A table as the design's block (AlignedChatBlocks): its size and Copy and Expand, then the table in its own sideways scroll. */
export function tableBlock(token: { header: any[]; rows: any[][] }, inline: (tokens: any) => string): string {
    const align = (cell: any) => (cell.align ? ` align="${cell.align}"` : '')
    const head = token.header.map((cell: any) => `<th scope="col"${align(cell)}>${inline(cell.tokens)}</th>`).join('')
    const rows = token.rows.map((row: any[]) => `<tr>${row.map((cell: any) => `<td${align(cell)}>${inline(cell.tokens)}</td>`).join('')}</tr>`).join('')
    const size = escapeHtml([tn('chat_table_rows', token.rows.length), tn('chat_table_cols', token.header.length)].join(' · '))
    const bar =
        `<div class="hq-blk-h"><span>${size}</span>` +
        `<button type="button" class="a-ib sm" data-table-copy aria-label="${escapeHtml(t('chat_table_copy'))}"><span class="hq-ic hq-ic-copy" aria-hidden="true"></span></button>` +
        `<button type="button" class="a-ib sm" data-table-expand aria-label="${escapeHtml(t('chat_table_expand'))}"><span class="hq-ic hq-ic-expand" aria-hidden="true"></span></button></div>`
    return `<div class="hq-blk">${bar}<div class="a-scroll-x" tabindex="0" role="region" aria-label="${size}"><table class="a-table"><thead><tr>${head}</tr></thead><tbody>${rows}</tbody></table></div></div>`
}

/** A table's cells as tab-separated lines, the way a spreadsheet pastes them. */
export function tableText(table: HTMLTableElement): string {
    return Array.from(table.rows)
        .map((row) => Array.from(row.cells).map((cell) => (cell.textContent ?? '').trim()).join('\t'))
        .join('\n')
}

/** Resolves once chat replies render on their first paint: now, since nothing is waited for. */
export const markdownReady = () => Promise.resolve()

/** `bare` drops the frontmatter panel and selection toolbar, for chat bubbles; a live one is a reply still being written. */
export function MarkdownViewer({ content, activePath, zoom, bare, live, onOpenFile }: { content: string; activePath?: string; zoom?: number; bare?: boolean; live?: boolean; onOpenFile?: (path: string) => void }) {
    const [html, setHtml] = useState(() => firstHtml(content, bare, live))
    // The same object while the html is the same: React 19 sets innerHTML again for a new `{ __html }`
    // object even when the text is equal, which redrew every message in the chat on each keystroke.
    const inner = useMemo(() => ({ __html: html }), [html])
    const [frontmatter, setFrontmatter] = useState<Record<string, string>>({})
    // A table opened on its own, at the width the page allows.
    const [expanded, setExpanded] = useState<string | null>(null)
    const containerRef = useRef<HTMLDivElement>(null)
    const setChatDraft = useHQStore((s) => s.setChatDraft)

    // The shell opens Chat with the text as its draft (it owns the router).
    const handleSendSelection = (text: string) => {
        setChatDraft(text)
        window.dispatchEvent(new Event('hq:open-chat'))
    }

    useEffect(() => {
        let active = true

        async function processContent() {
            // 1. Extract frontmatter
            let md = content || ''
            const fm: Record<string, string> = {}

            // Chat replies have no frontmatter, and one may open with a horizontal rule.
            const fmMatch = bare ? null : md.match(/^\uFEFF?---\r?\n([\s\S]*?)\r?\n---\r?\n/)
            if (fmMatch) {
                md = md.slice(fmMatch[0].length)
                const lines = fmMatch[1].split('\n')
                lines.forEach(line => {
                    const colonIdx = line.indexOf(':')
                    if (colonIdx > 0) {
                        const key = line.slice(0, colonIdx).trim()
                        const val = line.slice(colonIdx + 1).trim()
                        fm[key] = val
                    }
                })
            }
            setFrontmatter(fm)

            const result = renderHtml(md, !!bare, !live)
            if (active) setHtml(result)
            // A code block drawn plain while the highlighter loaded is drawn again once it has.
            if (result.includes(PENDING_COLOUR)) {
                await loadHighlighter()
                if (active) setHtml(renderHtml(md, !!bare, !live))
            }
        }

        processContent().catch((err) => {
            console.warn('MarkdownViewer: render failed, showing plain text', err)
            if (active) setHtml(`<div style="white-space: pre-wrap">${escapeHtml(content || '')}</div>`)
        })
        return () => { active = false }
    }, [content, bare, live])

    // A link to a file HQ says it made may name one that was never written: flag it before it is clicked.
    useEffect(() => {
        const container = containerRef.current
        if (!container) return
        let active = true
        container.querySelectorAll<HTMLAnchorElement>('a.md-link').forEach((link) => {
            if (link.hasAttribute('data-vault-note')) return
            const file = link.getAttribute('data-vault-file') ?? vaultFileLinkTarget(link.getAttribute('href'))
            if (!file) return
            void vaultFileExists(file).then((exists) => {
                if (!active || exists) return
                link.classList.add('md-link-missing')
                const note = document.createElement('span')
                note.className = 'md-link-missing-note a-cap a-muted'
                note.textContent = ` ${t('chat_file_link_missing')}`
                link.after(note)
            })
        })
        return () => { active = false }
    }, [html])

    // Delegated handler for code-copy buttons and vault note links
    useEffect(() => {
        const container = containerRef.current
        if (!container) return
        const handler = (e: MouseEvent) => {
            const btn = (e.target as Element).closest<HTMLElement>('[data-copy-text]')
            if (btn) {
                const text = decodeURIComponent(btn.getAttribute('data-copy-text') ?? '')
                navigator.clipboard.writeText(text).then(() => {
                    btn.textContent = t('chat_copied')
                    setTimeout(() => { btn.textContent = t('chat_copy') }, 1500)
                }).catch(() => {})
                return
            }

            const idChip = (e.target as Element).closest<HTMLElement>('[data-id-chip]')
            if (idChip) {
                // A tap shows the whole id, and another tap the short one again.
                const full = idChip.getAttribute('data-id-chip') ?? ''
                const showing = idChip.getAttribute('aria-expanded') === 'true'
                idChip.setAttribute('aria-expanded', showing ? 'false' : 'true')
                idChip.textContent = showing ? shortId(full).short : full
                return
            }

            const tableBtn = (e.target as Element).closest<HTMLElement>('[data-table-copy],[data-table-expand]')
            const table = tableBtn?.closest('.hq-blk')?.querySelector('table')
            if (tableBtn && table) {
                if (tableBtn.hasAttribute('data-table-expand')) setExpanded(table.outerHTML)
                else void navigator.clipboard.writeText(tableText(table)).then(() => toastNotice(t('chat_table_copied'))).catch(() => undefined)
                return
            }

            const noteBtn = (e.target as Element).closest<HTMLElement>('[data-vault-note]')
            if (noteBtn) {
                e.preventDefault()
                const notePath = noteBtn.getAttribute('data-vault-note')
                if (notePath) {
                    useVaultNoteStore.getState().openNote(notePath, noteBtn)
                }
                return
            }

            const openOrDownloadFile = (file: string, trigger: HTMLElement) => {
                if (isHtmlPath(file)) {
                    if (onOpenFile) onOpenFile(file)
                    else useVaultNoteStore.getState().openNote(file, trigger)
                    return
                }
                const missing = () => toastNotice(t('chat_file_link_missing'))
                // What HQ can show opens in HQ: the shell owns the router, so it is told which file.
                if (hasFilePage(file)) {
                    void vaultFileExists(file).then((exists) => {
                        if (exists) window.dispatchEvent(new CustomEvent('hq:open-file', { detail: file }))
                        else missing()
                    })
                    return
                }
                downloadVaultFile(file, file.split('/').pop() ?? file).catch(missing)
            }

            const fileBtn = (e.target as Element).closest<HTMLElement>('[data-vault-file]')
            if (fileBtn) {
                e.preventDefault()
                const filePath = fileBtn.getAttribute('data-vault-file')
                if (filePath) openOrDownloadFile(filePath, fileBtn)
                return
            }

            const link = (e.target as Element).closest<HTMLAnchorElement>('a')
            if (link) {
                const target = vaultLinkTarget(link.getAttribute('href'))
                if (target) {
                    e.preventDefault()
                    useVaultNoteStore.getState().openNote(target, link)
                    return
                }
                const file = vaultFileLinkTarget(link.getAttribute('href'))
                if (file) {
                    e.preventDefault()
                    openOrDownloadFile(file, link)
                }
            }
        }
        // The inline-code note or file chip is not a native button, so Enter and Space click it.
        const keyHandler = (e: KeyboardEvent) => {
            if (e.key !== 'Enter' && e.key !== ' ') return
            const chip = (e.target as Element).closest<HTMLElement>('code[data-vault-note],code[data-vault-file]')
            if (!chip) return
            e.preventDefault()
            chip.click()
        }
        container.addEventListener('click', handler)
        container.addEventListener('keydown', keyHandler)
        return () => {
            container.removeEventListener('click', handler)
            container.removeEventListener('keydown', keyHandler)
        }
    }, [html])

    return (
        <div className="markdown-viewer relative" key={activePath} ref={containerRef} style={zoom && zoom !== 1 ? { zoom: `${zoom}` } as React.CSSProperties : undefined}>
            {!bare && <SelectionToolbar containerRef={containerRef} onSendAction={handleSendSelection} />}
            {!bare && Object.keys(frontmatter).length > 0 && (
                <details className="md-props">
                    <summary>
                        <ChevronRight className="a-ic xs" aria-hidden="true" />
                        {t('note_properties')}
                        <em className="a-count">{Object.keys(frontmatter).length}</em>
                    </summary>
                    <dl>
                        {Object.entries(frontmatter).map(([k, v]) => (
                            <div key={k}>
                                <dt>{k}</dt>
                                <dd>{v}</dd>
                            </div>
                        ))}
                    </dl>
                </details>
            )}

            <div
                className="md-content"
                dangerouslySetInnerHTML={inner}
            />
            {expanded && (
                <Sheet title={t('chat_table_full_title')} placement="center" className="hq-table-full" onClose={() => setExpanded(null)}>
                    {/* Already sanitized: it is a table taken from this viewer's own rendered HTML. */}
                    <div className="a-scroll-x" dangerouslySetInnerHTML={{ __html: expanded }} />
                </Sheet>
            )}
        </div>
    )
}
