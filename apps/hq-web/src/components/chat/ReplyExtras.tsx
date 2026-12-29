import { useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ChevronRight, FileText, Globe, File as FileIcon, FileImage, FileSpreadsheet, Presentation } from 'lucide-react'
import { downloadVaultFile, getExportFormats, getNote, makeExport } from '~/lib/vaultApi'
import { readHqmd } from '~/lib/hqmd'
import { isHtmlPath } from '~/lib/htmlDashboard'
import { computeSheet, formatValue, readSheet, type Sheet } from '~/lib/sheetCalc'
import { useServerValues } from '../suite/useServerValues'
import { Link } from '@tanstack/react-router'
import { t } from '~/strings'
import { useAssetUrl } from '~/lib/useAssetUrl'
import { fileTypeLabel, showsThumbnail, sizeLabel, type FileKind, type ReplyFile } from '~/lib/replyFiles'
import type { MadeNote, SourceKind } from '~/lib/replySources'
import { folderLabel } from '~/lib/workPane'

const KIND_ICON: Record<SourceKind, typeof FileText> = { note: FileText, file: FileIcon, web: Globe }

export function SourceIcon({ kind }: { kind: SourceKind }) {
  const Icon = KIND_ICON[kind]
  return <Icon className="a-ic xs" aria-hidden="true" />
}

/** Something HQ made in this reply: kind, title, where it was saved, then Peek (a read-only look over the chat) and Open in Vault. */
export function MadeCard({ note, onOpen }: { note: MadeNote; onOpen: (note: MadeNote) => void }) {
  const folder = folderLabel(note.path)
  return (
    <div className="hq-made hq-made-col">
      <div className="hq-made-row">
      <FileText className="a-ic" aria-hidden="true" />
      <button type="button" className="hq-made-main hq-made-open" onClick={() => onOpen(note)}>
        <b>{note.title}</b>
        <span className="a-cap a-muted">{t('chat_made_saved', { folder })}</span>
      </button>
      <ChevronRight className="a-ic sm a-muted hq-made-chev" aria-hidden="true" />
      <button type="button" className="a-chip" onClick={() => onOpen(note)}>
        {t('chat_peek')}
      </button>
      <Link to="/notes/$" params={{ _splat: note.path }} className="a-chip">
        {t('chat_open_in_notes')}
      </Link>
      </div>
      <SheetPreview path={note.path} />
    </div>
  )
}

const KIND_LABEL = {
  sheet: 'chat_file_kind_sheet',
  doc: 'chat_file_kind_doc',
  slides: 'chat_file_kind_slides',
  pdf: 'chat_file_kind_pdf',
  image: 'chat_file_kind_image',
  page: 'chat_file_kind_page',
  file: 'chat_file_kind_file',
} as const

const KIND_FILE_ICON: Record<FileKind, typeof FileText> = {
  sheet: FileSpreadsheet,
  doc: FileText,
  slides: Presentation,
  pdf: FileText,
  image: FileImage,
  page: Globe,
  file: FileIcon,
}

function noteTitle(path: string): string {
  return (path.split('/').filter(Boolean).pop() ?? path).replace(/\.md$/, '')
}

/** A file this reply made: its name, kind and size, what the export kept, and Open and Download. */
export function FileCard({ file, onOpenNote }: { file: ReplyFile; onOpenNote?: (note: MadeNote) => void }) {
  const url = useAssetUrl(file.path)
  const note = file.note
  const openTarget = isHtmlPath(file.path) ? { title: file.name, path: file.path } : note ? { title: noteTitle(note), path: note } : null
  const KindIcon = KIND_FILE_ICON[file.kind]
  const typeLabel = fileTypeLabel(file)
  return (
    <div className="hq-made hq-made-col">
      <div className="hq-made-row hq-made-file">
        <KindIcon className="a-ic" aria-hidden="true" />
        <span className="hq-made-main">
          <span className="hq-made-type a-cap">{typeLabel || t(KIND_LABEL[file.kind])}</span>
          <b title={file.name}>{file.name}</b>
          <span className="a-cap a-muted">{`${t(KIND_LABEL[file.kind])} · ${sizeLabel(file.size)}`}</span>
        </span>
        {openTarget && onOpenNote ? (
          <button type="button" className="a-btn secondary compact" onClick={() => onOpenNote(openTarget)}>
            {t('chat_file_open')}
          </button>
        ) : (
          <Link to="/notes/$" params={{ _splat: file.path }} className="a-btn secondary compact">
            {t('chat_file_open')}
          </Link>
        )}
        {note ? (
          <ExportList note={note} />
        ) : (
          <a className="a-btn secondary compact" href={url ?? undefined} download={file.name}>
            {t('chat_file_download')}
          </a>
        )}
      </div>
      {showsThumbnail(file) && url && (
        <Link to="/notes/$" params={{ _splat: file.path }} className="hq-made-thumb">
          <img src={url} alt={file.name} loading="lazy" decoding="async" />
        </Link>
      )}
      {file.fidelity && <span className="a-cap a-muted">{file.fidelity}</span>}
    </div>
  )
}

const EXPORT_LABEL = {
  xlsx: 'export_format_xlsx',
  csv: 'export_format_csv',
  pdf: 'export_format_pdf',
  docx: 'export_format_docx',
  pptx: 'export_format_pptx',
  md: 'export_format_md',
} as const

type ExportFormat = keyof typeof EXPORT_LABEL

/** Export: the formats this note can be saved as, then the file, and one line on what it kept. */
function ExportList({ note }: { note: string }) {
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  const [line, setLine] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const formats = useQuery({ queryKey: ['export-formats', note], queryFn: () => getExportFormats(note), enabled: open, staleTime: 60_000, retry: false })
  const run = async (format: string) => {
    setBusy(format)
    setFailed(false)
    try {
      const made = await makeExport(note, format)
      const file = made.files[0]
      if (file) await downloadVaultFile(file.path, file.name)
      setLine(made.fidelity)
    } catch {
      setFailed(true)
    } finally {
      setBusy(null)
    }
  }
  return (
    <>
      <button type="button" className="a-btn secondary compact" aria-expanded={open} onClick={() => setOpen(!open)}>
        {t('chat_file_export')}
      </button>
      {open && (
        <div role="group" aria-label={t('chat_file_export')} className="a-chips">
          {(formats.data?.formats ?? []).filter((f): f is ExportFormat => f in EXPORT_LABEL).map((f) => (
            <button key={f} type="button" className="a-chip" disabled={busy !== null} onClick={() => void run(f)}>
              {busy === f ? t('chat_file_exporting') : t(EXPORT_LABEL[f])}
            </button>
          ))}
        </div>
      )}
      {line && <span role="status" className="a-cap a-muted">{line}</span>}
      {failed && <span role="alert" className="a-cap a-warn-t">{t('chat_file_export_failed')}</span>}
    </>
  )
}

const PREVIEW_ROWS = 3

/** The first rows of a sheet a reply made, so a person sees what it is before opening it. Other notes show nothing here. */
function SheetPreview({ path }: { path: string }) {
  const note = useQuery({ queryKey: ['pane-note', path], queryFn: () => getNote(path), staleTime: 60_000, retry: false })
  const content = note.data?.content
  const sheet = content ? readHqmd(content).blocks.map(readSheet).find((x) => x !== null) : null
  if (!content || !sheet || readHqmd(content).kind !== 'sheet') return null
  return <PreviewTable path={path} sheet={sheet} />
}

/** The rows shown. A formula the browser cannot work out is asked of HQ, so the chat shows the number the file will. */
function PreviewTable({ path, sheet }: { path: string; sheet: Sheet }) {
  const shown = useMemo(() => ({ ...sheet, rows: sheet.rows.slice(0, PREVIEW_ROWS) }), [sheet])
  const cells = useMemo(() => computeSheet(shown), [shown])
  const server = useServerValues(path, 0, shown, cells)
  const total = sheet.totalRows ?? sheet.rows.length
  const more = total > PREVIEW_ROWS
  return (
    <div className="hq-made-preview">
      <table className="su-preview">
        <thead>
          <tr>
            {sheet.header.map((h) => (
              <th key={h}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {sheet.rows.slice(0, PREVIEW_ROWS).map((row, r) => (
            <tr key={r}>
              {row.map((raw, c) => {
                const cell = cells[r]?.[c]
                const theirs = !cell?.ok && raw.startsWith('=') ? server.get(`${r}:${c}`) : undefined
                return <td key={c}>{cell?.ok ? formatValue(cell.value, sheet.types[c]) : theirs && !theirs.error ? theirs.text : raw}</td>
              })}
            </tr>
          ))}
        </tbody>
      </table>
      {more && <p className="a-cap a-muted">{t('suite_preview_rows', { shown: String(PREVIEW_ROWS), total: String(total) })}</p>}
    </div>
  )
}
