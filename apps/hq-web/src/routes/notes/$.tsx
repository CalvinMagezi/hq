import { createFileRoute, useNavigate } from '@tanstack/react-router'
import { lazy, Suspense, useState, useEffect, useCallback, useMemo, useRef, type CSSProperties } from 'react'
import { marked } from 'marked'
import DOMPurify from 'dompurify'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { FileQuestion } from 'lucide-react'
import { deleteNote, restoreNote, togglePinNote, type DirEntry, type NoteTreeNode } from '~/lib/vaultApi'
import { exportGate, exportKeys, exportOptionsFor, openPrintWindow, replaceOrPushToast, runNoteExport, type NoteExportFormat } from '~/lib/noteExport'
import { t } from '~/strings'
import { Dialog, workingLabel } from '~/components/ui/Dialog'
import { toastAlert, toastUndo } from '~/lib/toast'
import { isSharedComputer } from '~/lib/sharedComputer'
import { useInHub } from '~/lib/hubWindow'
import { useEdition } from '~/lib/edition'
import { hqAnswers, useSharedConnection } from '~/lib/connection'
import { AboutNote } from '~/components/notes/AboutNote'
import { noteQuery, noteTreeQuery, vaultKeys } from '~/lib/queries'
import { NoteBody } from '~/components/suite/NoteBody'
import { MoveNote } from '~/components/vault/MoveNote'
import { ImageViewer } from '~/components/ImageViewer'
import { NoteEditor } from '~/components/NoteEditor'
import { clearEdit, wantsEdit } from '~/lib/newMeeting'
import { SuiteBar } from '~/components/notes/SuiteBar'
import { NotePages } from '~/components/notes/NotePages'
import { hasPages, suiteKindOf, suiteSourceOf } from '~/lib/suiteApi'
import { useHQStore } from '~/store/hqStore'
import { CopyPathMenu, type CopyMenuState } from '~/components/CopyPathMenu'
import { ExportMenu, type ExportMenuState } from '~/components/ExportMenu'
import { usePersistedState } from '~/lib/usePersistedState'
import { useAppAtLeast } from '~/lib/useAppWidth'
import { acceptNoteWidth, DEFAULT_NOTE_WIDTH, noteWidthCss } from '~/lib/noteWidth'
import { NoteTasks } from '~/components/tasks/NoteTasks'
import { AskDock, focusAsk } from '~/components/notes/AskDock'
import { FolderView, NoteBar, NoteLayout, NoteMeta, SiblingLinks, BackLink } from '~/components/vault/NoteViews'
import { VaultMissing } from '~/components/vault/VaultMissing'
import { TopicChips } from '~/components/vault/TopicChips'
import { useNameTheTab } from '~/lib/docTitle'
import type { TopicRef } from '~/lib/topicRef'
import { countNotes, existsInTree, parentPath } from '~/components/vault/noteRows'
import { useNoteDraft } from '~/lib/noteDrafts'
import { stripFrontmatter } from '~/lib/noteConflict'
import '~/components/vault/notes.css'

const MD_ZOOM_MIN = 0.7
const MD_ZOOM_MAX = 1.6
const MD_ZOOM_STEP = 0.1
/** The width from which the About panel docks beside the note (the panes' own rule). */
const DOCKED_FROM = 1400

// Lazy-load heavy viewer components to reduce initial bundle
const PdfViewer = lazy(() => import('~/components/PdfViewer').then(m => ({ default: m.PdfViewer })))
const CodeViewer = lazy(() => import('~/components/CodeViewer').then(m => ({ default: m.CodeViewer })))
/** Files the server reads into a preview, so no browser parses an untrusted workbook or document. */
const OFFICE_EXTENSIONS = ['docx', 'xlsx', 'xls', 'pptx']
const OfficePreview = lazy(() => import('~/components/OfficePreview').then(m => ({ default: m.OfficePreview })))
const HtmlViewer = lazy(() => import('~/components/HtmlViewer').then(m => ({ default: m.HtmlViewer })))

export const Route = createFileRoute('/notes/$')({
    component: VaultFileRoute,
    // Data comes from the saved copy first, then the Rust API, so render client-side.
    ssr: false,
})

/** Files carry an extension; a folder's last part has none. */
const isFolderPath = (path: string) => !/\.[^./]+$/.test(path)

/** Shows the saved copy of a note at once; mounts the view only once data exists. */
function VaultFileRoute() {
    const filePath = Route.useParams()._splat || ''
    const note = useQuery(noteQuery(filePath))
    const tree = useQuery(noteTreeQuery('Notebooks'))
    // HQ opens a note by a short name too. Everything else (saving, pinning, the drawn pages) needs
    // the full path, so the address moves to it.
    const full = note.data && !note.data.isDir && note.data.path !== filePath ? note.data.path : undefined
    const queryClient = useQueryClient()
    const navigate = useNavigate()
    useEffect(() => {
        if (!full) return
        queryClient.setQueryData(vaultKeys.note(full), note.data)
        void navigate({ to: '/notes/$', params: { _splat: full }, search: true, hash: true, replace: true })
    }, [full])
    if (!note.data || full) {
        return (
            <div className="an-home">
                {note.isError ? (
                    <div role="alert" className="a-empty">
                        <span className="a-empty-ic"><FileQuestion className="a-ic" aria-hidden="true" /></span>
                        <p>{t(isFolderPath(filePath) ? 'notes_folder_load_failed' : 'notes_load_failed')}</p>
                        <button type="button" className="a-btn compact secondary" onClick={() => void note.refetch()}>{t('settings_try_again')}</button>
                        <BackLink path={filePath} />
                    </div>
                ) : (
                    <div role="status" aria-label={t('notes_viewer_loading')}>
                        <span className="a-skel t" />
                        <span className="a-skel t" />
                        <span className="a-skel t" />
                    </div>
                )}
            </div>
        )
    }
    // The server answers a missing note with an empty one. Under Notebooks the tree says whether it is there.
    if (!note.data.isDir && note.data.content === '' && filePath.startsWith('Notebooks/') && tree.data && !existsInTree(tree.data.tree, filePath)) {
        return <VaultMissing path={filePath} root={tree.data.tree} />
    }
    if (note.data.isDir) return <FolderRoute dirPath={filePath} entries={note.data.dirEntries ?? []} topics={note.data.topics ?? []} />
    return (
        <VaultFileView
            key={filePath}
            filePath={filePath}
            content={note.data.content}
            hash={note.data.hash}
            topics={note.data.topics ?? []}
        />
    )
}

/** When each note directly in the folder last changed, from the folder's tree. */
function noteTimes(tree: NoteTreeNode | undefined): Record<string, string> {
    const times: Record<string, string> = {}
    for (const child of tree?.children ?? []) if (child.type === 'file' && child.mtime) times[child.path] = child.mtime
    return times
}

function subfolderCounts(tree: NoteTreeNode | undefined): Record<string, number> {
    const counts: Record<string, number> = {}
    for (const child of tree?.children ?? []) if (child.type === 'dir') counts[child.path] = countNotes(child)
    return counts
}

function FolderRoute({ dirPath, entries, topics }: { dirPath: string; entries: DirEntry[]; topics: TopicRef[] }) {
    const tree = useQuery(noteTreeQuery(dirPath))
    const [moving, setMoving] = useState(false)
    // The top folder and the system folders stay where they are.
    const movable = dirPath.startsWith('Notebooks/') && !dirPath.split('/').some((p) => p.startsWith('_'))
    return (
        <>
            {moving && <MoveNote path={dirPath} kind="folder" onClose={() => setMoving(false)} />}
            <FolderView
                dirPath={dirPath}
                entries={entries}
                counts={subfolderCounts(tree.data?.tree)}
                mtimes={noteTimes(tree.data?.tree)}
                onNewHere={() => window.dispatchEvent(new CustomEvent('hq:open-quick-note', { detail: { folder: dirPath } }))}
                onMove={movable ? () => setMoving(true) : undefined}
                topicChips={dirPath.startsWith('Notebooks/') ? <TopicChips path={dirPath} kind="folder" topics={topics} /> : undefined}
            />
        </>
    )
}

function VaultFileView({ filePath, content, hash, topics }: {
    filePath: string
    content: string
    hash?: string
    topics: TopicRef[]
}) {
    const { setGlobalChatOpen, setChatDraft } = useHQStore()
    const queryClient = useQueryClient()
    const navigate = useNavigate()
    useNameTheTab((filePath.split('/').pop() ?? '').replace(/\.md$/i, ''))

    const ext = filePath.split('.').pop()?.toLowerCase() ?? ''
    const isMd = ext === 'md'
    const parent = parentPath(filePath)
    const siblings = useQuery({ ...noteTreeQuery(parent ?? ''), enabled: parent !== null })
    const siblingEntries: DirEntry[] = (siblings.data?.tree?.children ?? []).map((c) => ({ name: c.name, path: c.path, isDir: c.type === 'dir' }))

    // All hooks must be called unconditionally before any early returns
    const initialPinned = isMd && /^---[\s\S]*?^pinned:\s*true/m.test(content)
    const [isPinned, setIsPinned] = useState(initialPinned)
    const [pinning, setPinning] = useState(false)
    // A note just made by "New meeting" opens ready to type.
    const [startTyping] = useState(() => wantsEdit(filePath))
    const [editing, setEditing] = useState(startTyping)
    useEffect(() => clearEdit(filePath), [filePath])
    const draft = useNoteDraft(filePath)
    const unsaved = isMd && !editing && draft !== null && draft.text !== stripFrontmatter(content)
    const [moving, setMoving] = useState(false)
    const [sideOpen, setSideOpen] = useState(false)
    // From 1400 px the About panel is docked beside the note and can be folded away for good; below that it is a sheet.
    const docked = useAppAtLeast(DOCKED_FROM)
    const [aboutHidden, setAboutHidden] = usePersistedState('hq-note-about-hidden', false, (v) => typeof v === 'boolean')
    const [exporting, setExporting] = useState<NoteExportFormat | null>(null)
    const inHub = useInHub()
    const lite = useEdition() === 'lite'
    const connection = useSharedConnection()
    const [askShared, setAskShared] = useState<NoteExportFormat | null>(null)
    const [exportNote, setExportNote] = useState<string | null>(null)
    const leaveRef = useRef<((go: () => void) => void) | null>(null)
    const [exportMenu, setExportMenu] = useState<ExportMenuState | null>(null)
    const closeExportMenu = useCallback(() => setExportMenu(null), [])
    // Table formats are only offered for a note that has a table.
    const exportOptions = useMemo(() => exportOptionsFor(content), [content])
    const [copyMenu, setCopyMenu] = useState<CopyMenuState | null>(null)
    const closeCopyMenu = useCallback(() => setCopyMenu(null), [])

    const [mdZoom, setMdZoom] = usePersistedState(
        'hq-md-zoom',
        1,
        (v) => typeof v === 'number' && v >= MD_ZOOM_MIN && v <= MD_ZOOM_MAX,
    )

    const [noteWidth, setNoteWidth] = usePersistedState('hq-md-width', DEFAULT_NOTE_WIDTH, acceptNoteWidth)

    const setMdZoomPersisted = useCallback(
        (z: number) => setMdZoom(Math.max(MD_ZOOM_MIN, Math.min(MD_ZOOM_MAX, +z.toFixed(1)))),
        [setMdZoom],
    )

    const handleTogglePin = async () => {
        setPinning(true)
        try {
            await togglePinNote(filePath, !isPinned)
            setIsPinned(!isPinned)
            queryClient.invalidateQueries({ queryKey: vaultKeys.pinned })
        } finally {
            setPinning(false)
        }
    }

    // No question first: the note goes to the Trash, and Undo or the Trash page brings it back.
    const handleDelete = async () => {
        try {
            const { trash_path: trashPath } = await deleteNote(filePath)
            void queryClient.invalidateQueries({ queryKey: vaultKeys.all })
            toastUndo(
                t('note_deleted'),
                async () => {
                    await restoreNote(trashPath)
                    void queryClient.invalidateQueries({ queryKey: vaultKeys.all })
                },
                t('note_restored'),
                'undo.note_deleted',
            )
            void navigate({ to: '/notes' })
        } catch {
            toastAlert(t('note_delete_failed'))
        }
    }

    // The note answers on the page: the question goes to the chat from the field below, and the reply comes back as a card.
    const handleAskHq = () => focusAsk()

    const handleConvertToTask = () => {
        setChatDraft(
            `Convert this vault note into a task: ${filePath}. Use task_create_from_note to place it in the right Space > Folder > List, creating a new Space only if nothing fits.`,
        )
        setGlobalChatOpen(true)
    }

    // Server-rendered export in any of the offered formats. Touch devices get the share sheet
    // (WhatsApp, email, Drive); desktops get a download.
    const startExport = (format: NoteExportFormat) => {
        setExportMenu(null)
        const gate = exportGate({
            inHub,
            away: !hqAnswers(connection),
            shared: isSharedComputer(),
        })
        if (gate === 'window') setExportNote(t('note_window_export'))
        else if (gate === 'away') setExportNote(t('note_export_away'))
        else if (gate === 'ask') setAskShared(format)
        else void handleExport(format)
    }

    const handleExport = (format: NoteExportFormat) => {
        setExportNote(null)
        return runNoteExport({
            filePath,
            format,
            isBusy: () => exporting !== null,
            setBusy: setExporting,
            onFallbackPrintPdf: handlePrintPDF,
        })
    }

    // Browser print window: the fallback when the server has no PDF engine.
    const handlePrintPDF = async (toastId: number) => {
        const filename = filePath.split('/').pop()?.replace(/\.md$/, '') ?? 'note'

        // Strip YAML frontmatter before rendering
        const body = content.replace(/^---[\s\S]*?---\n?/, '')
        let html: string
        try { html = await marked.parse(body) } catch {
            replaceOrPushToast(toastId, { text: t('note_export_failed', { kind: t('note_export_kind_pdf') }), kind: 'alert' })
            return
        }
        // Escape filename and sanitize html to prevent XSS in the print window
        const escapeHtml = (s: string) => s.replace(/[<>&"']/g, c => ({ '<': '&lt;', '>': '&gt;', '&': '&amp;', '"': '&quot;', "'": '&#39;' }[c] ?? c))
        const safeFilename = escapeHtml(filename)
        const safeHtml = DOMPurify.sanitize(html, { USE_PROFILES: { html: true } })

        openPrintWindow(`<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>${safeFilename}</title>
<style>
  *, *::before, *::after { box-sizing: border-box; }
  body {
    font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif;
    font-size: 14px;
    line-height: 1.7;
    color: #1a1a2e;
    max-width: 760px;
    margin: 0 auto;
    padding: 48px 40px;
  }
  h1 { font-size: 26px; font-weight: 700; margin: 0 0 24px; border-bottom: 2px solid #e2e8f0; padding-bottom: 12px; }
  h2 { font-size: 20px; font-weight: 600; margin: 32px 0 12px; }
  h3 { font-size: 16px; font-weight: 600; margin: 24px 0 8px; }
  p { margin: 0 0 16px; }
  a { color: #3b82f6; }
  code {
    font-family: 'JetBrains Mono', 'Fira Code', monospace;
    font-size: 12px;
    background: #f1f5f9;
    padding: 2px 6px;
    border-radius: 4px;
  }
  pre {
    background: #f8fafc;
    border: 1px solid #e2e8f0;
    border-radius: 6px;
    padding: 16px;
    overflow-x: auto;
    margin: 0 0 16px;
  }
  pre code { background: none; padding: 0; font-size: 12px; }
  blockquote {
    border-left: 3px solid #94a3b8;
    margin: 0 0 16px;
    padding: 4px 0 4px 16px;
    color: #64748b;
  }
  table { width: 100%; border-collapse: collapse; margin: 0 0 16px; font-size: 13px; }
  th, td { border: 1px solid #e2e8f0; padding: 8px 12px; text-align: left; }
  th { background: #f8fafc; font-weight: 600; }
  ul, ol { margin: 0 0 16px; padding-left: 24px; }
  li { margin-bottom: 4px; }
  hr { border: none; border-top: 1px solid #e2e8f0; margin: 24px 0; }
  .meta { font-size: 11px; color: #94a3b8; margin-bottom: 32px; }
  @media print {
    body { padding: 0; max-width: 100%; }
    a { color: #1a1a2e; text-decoration: none; }
  }
</style>
</head>
<body>
<h1>${safeFilename}</h1>
<p class="meta">${escapeHtml(filePath)} · ${new Date().toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' })}</p>
${safeHtml}
<script>window.onload = () => { window.print(); }<\/script>
</body>
</html>`, toastId)
    }

    // File rendering
    let viewer
    if (filePath.endsWith('.pdf')) {
        viewer = <PdfViewer path={filePath} />
    } else if (/^(png|jpe?g|gif|webp|svg)$/.test(ext)) {
        viewer = <ImageViewer path={filePath} />
    } else if (ext === 'md') {
        if (editing) {
            viewer = (
                <NoteEditor
                    cursorUnder={startTyping ? '## Notes' : undefined}
                    content={content}
                    filePath={filePath}
                    base={hash}
                    leaveRef={leaveRef}
                    onSaved={() => queryClient.invalidateQueries({ queryKey: vaultKeys.note(filePath) })}
                />
            )
        } else {
            const suiteSource = suiteSourceOf(content)
            viewer = (
                <>
                    {suiteSource && (
                        <SuiteBar
                            source={suiteSource}
                            onChanged={() => queryClient.invalidateQueries({ queryKey: vaultKeys.note(filePath) })}
                        />
                    )}
                    {hasPages(suiteKindOf(content)) && <NotePages path={filePath} kind={suiteKindOf(content)} rev={hash} />}
                    {!content.trim() && <p className="a-muted">{t('note_drawer_empty')}</p>}
                    <NoteBody content={content} activePath={filePath} zoom={mdZoom} hash={hash} onSaved={() => queryClient.invalidateQueries({ queryKey: vaultKeys.note(filePath) })} />
                </>
            )
        }
    } else if (OFFICE_EXTENSIONS.includes(ext)) {
        viewer = <OfficePreview path={filePath} />
    } else if (ext === 'html' || ext === 'htm') {
        viewer = <HtmlViewer content={content} path={filePath} />
    } else {
        viewer = <CodeViewer content={content} path={filePath} />
    }

    const toggleEditing = () => (editing && leaveRef.current ? leaveRef.current(() => setEditing(false)) : setEditing(!editing))

    const body = (
        <Suspense fallback={<span role="status" className="a-skel t" aria-label={t('notes_viewer_loading')} />}>
            <div className="an-md" style={{ '--note-w': noteWidthCss(noteWidth) } as CSSProperties}>
                {unsaved && (
                    <div role="status" className="a-banner">
                        <span>{t('note_draft_waiting')}</span>
                        <button type="button" className="a-link" onClick={() => setEditing(true)}>{t('note_leave_keep')}</button>
                    </div>
                )}
                {isMd && <NoteMeta path={filePath} />}
                {isMd && !editing && filePath.startsWith('Notebooks/') && <TopicChips path={filePath} kind="note" topics={topics} />}
                {viewer}
                {exportNote && <p role="status" className="a-body-sm a-muted">{exportNote}</p>}
                {isMd && !editing && <NoteTasks path={filePath} />}
                {isMd && !editing && parent !== null && siblings.data && <SiblingLinks parent={parent} entries={siblingEntries} current={filePath} />}
            </div>
            {isMd && !editing && !lite && <AskDock path={filePath} width={noteWidthCss(noteWidth)} />}
        </Suspense>
    )

    return (
        <>
            {moving && <MoveNote path={filePath} onClose={() => setMoving(false)} />}
            <NoteLayout
                filePath={filePath}
                side={isMd ? <AboutNote path={filePath} /> : undefined}
                sideOpen={sideOpen}
                sideHidden={aboutHidden}
                docked={docked}
                onToggleSide={() => (docked ? setAboutHidden(!aboutHidden) : setSideOpen(!sideOpen))}
                onMore={(e) => {
                    const rect = e.currentTarget.getBoundingClientRect()
                    setCopyMenu({ relPath: filePath, x: rect.right - 300, y: rect.bottom + 6 })
                }}
                bar={
                    isMd ? (
                        <NoteBar
                            editing={editing}
                            pinned={isPinned}
                            pinning={pinning}
                            exporting={exporting !== null}
                            exportOpen={exportMenu !== null}
                            onEdit={toggleEditing}
                            onAsk={handleAskHq}
                            lite={lite}
                            onTask={handleConvertToTask}
                            onPin={handleTogglePin}
                            onDelete={() => void handleDelete()}
                            onMove={() => setMoving(true)}
                            onExport={(e) => {
                                const rect = e.currentTarget.getBoundingClientRect()
                                setExportMenu({ x: rect.left, y: rect.bottom + 6 })
                            }}
                        />
                    ) : undefined
                }
            >
                {body}
            </NoteLayout>
            <CopyPathMenu
                menu={copyMenu}
                onClose={closeCopyMenu}
                onLinked={(p) => queryClient.invalidateQueries({ queryKey: vaultKeys.note(p) })}
                zoom={isMd && !editing ? {
                    pct: Math.round(mdZoom * 100),
                    canSmaller: mdZoom > MD_ZOOM_MIN,
                    canLarger: mdZoom < MD_ZOOM_MAX,
                    modified: mdZoom !== 1,
                    onSmaller: () => setMdZoomPersisted(mdZoom - MD_ZOOM_STEP),
                    onLarger: () => setMdZoomPersisted(mdZoom + MD_ZOOM_STEP),
                    onReset: () => setMdZoomPersisted(1),
                } : undefined}
                width={isMd ? { value: noteWidth, onChange: setNoteWidth } : undefined}
            />
            <ExportMenu menu={exportMenu} options={exportOptions} busy={exporting} title={filePath.split('/').pop()?.replace(/\.md$/, '') ?? 'note'} onPick={startExport} onClose={closeExportMenu} />
            {askShared && (
                <Dialog
                    kind="ask"
                    title={t('note_export_shared_title')}
                    body={t('note_export_shared_body')}
                    keepLabel={t('note_export_shared_keep')}
                    actLabel={t('note_export_shared_act', { kind: t(exportKeys(askShared).kind) })}
                    busyLabel={workingLabel()}
                    onKeep={() => setAskShared(null)}
                    onAct={() => {
                        const f = askShared
                        setAskShared(null)
                        void handleExport(f)
                    }}
                />
            )}
        </>
    )
}
