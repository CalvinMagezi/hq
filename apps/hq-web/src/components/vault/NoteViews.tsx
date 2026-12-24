import { useState, type MouseEvent, type ReactNode } from 'react'
import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { ArrowLeft, Download, FileText, Folder, FolderInput, ListChecks, MessageSquare, MoreHorizontal, PanelRight, Pencil, Pin, PinOff, Eye, Plus, Trash2 } from 'lucide-react'
import type { DirEntry } from '~/lib/vaultApi'
import { currentVersion, fetchNoteVersions, reviewTag, whoWrote } from '~/lib/noteReview'
import { relTime } from '~/lib/time'
import { Panes, PaneHead } from '~/components/ui/Panes'
import { whoText } from '~/components/notes/NoteHistory'
import { ReviewTag } from '~/components/notes/ReviewTag'
import { t, tn } from '~/strings'
import { usePersistedState } from '~/lib/usePersistedState'
import { acceptFolderSort, FOLDER_NOTE_LIMIT, noteName, parentPath, siblingsAround, sortFolderNotes, type FolderSort } from './noteRows'
import './notes.css'

const NOTES_HOME = '/notes'

/** The back control of a pane head: up one folder, or to Notes home from a top-level path. */
export function BackLink({ path }: { path: string }) {
    const parent = parentPath(path)
    const name = parent ? noteName(parent) : t('notes_your_notes')
    const label = t('notes_back_to', { name })
    return parent ? (
        <Link to="/notes/$" params={{ _splat: parent }} className="a-ib a-back" aria-label={label}>
            <ArrowLeft className="a-ic" aria-hidden="true" />
        </Link>
    ) : (
        <Link to={NOTES_HOME} className="a-ib a-back" aria-label={label}>
            <ArrowLeft className="a-ic" aria-hidden="true" />
        </Link>
    )
}

interface FolderViewProps {
    dirPath: string
    entries: DirEntry[]
    /** Notes inside each sub-folder, by path, once known. */
    counts?: Record<string, number>
    /** When each note last changed, by path, once known (from the folder's tree). */
    mtimes?: Record<string, string>
    onNewHere: () => void
    /** Opens the sheet that moves or renames this folder; not given for the Vault's top folder. */
    onMove?: () => void
    /** The topics the folder is bound to, and the way to bind it to one; not given without chat. */
    topicChips?: ReactNode
}

/** A folder: its sub-folders, then its notes A to Z or newest first. A long list stops at 25 until "See all". */
export function FolderView({ dirPath, entries, counts, mtimes, onNewHere, onMove, topicChips }: FolderViewProps) {
    const [all, setAll] = useState(false)
    const folders = entries.filter((e) => e.isDir)
    const [sort, setSort] = usePersistedState<FolderSort>('hq-folder-sort', 'name', acceptFolderSort)
    const notes = sortFolderNotes(entries.filter((e) => !e.isDir), sort, mtimes)
    const shown = all ? notes : notes.slice(0, FOLDER_NOTE_LIMIT)
    return (
        <Panes
            detailLabel={noteName(dirPath)}
            detail={
                <>
                    <PaneHead title={noteName(dirPath)} back={<BackLink path={dirPath} />}>
                        {onMove && (
                            <button type="button" className="a-btn quiet compact" onClick={onMove}>
                                <FolderInput className="a-ic" aria-hidden="true" />
                                <span className="an-head-lbl">{t('notes_move_folder')}</span>
                            </button>
                        )}
                        <button type="button" className="a-btn compact" onClick={onNewHere}>
                            <Plus className="a-ic" aria-hidden="true" />
                            {t('notes_new_note_here')}
                        </button>
                    </PaneHead>
                    <div className="an-home">
                        <p className="a-body-sm a-muted">{tn('notes_in_folder_count', entries.length)}</p>
                        {topicChips}
                        {folders.length > 0 && (
                            <>
                                <p className="a-grp">
                                    {t('notes_folders')}
                                    <em className="a-count">{folders.length}</em>
                                </p>
                                <div className="an-rows">
                                    {folders.map((f) => (
                                        <Link key={f.path} to="/notes/$" params={{ _splat: f.path }} className="a-row">
                                            <span className="a-av" aria-hidden="true"><Folder className="a-ic" /></span>
                                            <span className="a-row-main"><b>{f.name}</b></span>
                                            {counts?.[f.path] !== undefined && <span className="a-body-sm a-muted">{counts[f.path]}</span>}
                                        </Link>
                                    ))}
                                </div>
                            </>
                        )}
                        <p className="a-grp">
                            {t(sort === 'newest' ? 'notes_newest_first' : 'notes_a_to_z')}
                            <em className="a-count">{notes.length}</em>
                        </p>
                        {notes.length > 1 && (
                            <div className="a-chips an-sort" role="radiogroup" aria-label={t('notes_sort_label')}>
                                {(['name', 'newest'] as const).map((mode) => (
                                    <button key={mode} type="button" role="radio" aria-checked={sort === mode} className="a-chip" onClick={() => setSort(mode)}>
                                        {t(mode === 'name' ? 'notes_sort_name' : 'notes_sort_newest')}
                                    </button>
                                ))}
                            </div>
                        )}
                        {notes.length === 0 && <p className="a-body-sm a-muted">{t('notes_no_notes_yet')}</p>}
                        <div className="an-rows">
                            {shown.map((n) => (
                                <Link key={n.path} to="/notes/$" params={{ _splat: n.path }} className="a-row">
                                    <span className="a-av" aria-hidden="true"><FileText className="a-ic" /></span>
                                    <span className="a-row-main"><b>{noteName(n.path)}</b></span>
                                    {mtimes?.[n.path] && <span className="a-body-sm a-muted">{relTime(mtimes[n.path])}</span>}
                                </Link>
                            ))}
                        </div>
                        {!all && FOLDER_NOTE_LIMIT < notes.length && (
                            <button type="button" className="a-btn secondary" onClick={() => setAll(true)}>
                                {t('notes_see_all', { n: notes.length })}
                            </button>
                        )}
                    </div>
                </>
            }
        />
    )
}

/** Where a note lives, who last saved it, and whether anyone checked it. */
export function NoteMeta({ path }: { path: string }) {
    const versions = useQuery({ queryKey: ['note-versions', path], queryFn: () => fetchNoteVersions(path), retry: false })
    const now = versions.data ? currentVersion(versions.data) : null
    return (
        <div className="an-meta">
            {now && <span>{t('notes_saved_by', { who: whoText(whoWrote(now)), when: relTime(now.written_at) })}</span>}
            {/* A note HQ never saw saved has nothing to say here; About this note explains it. */}
            {now && reviewTag(now) !== 'unknown' && <ReviewTag kind={reviewTag(now)} />}
        </div>
    )
}

interface NoteBarProps {
    editing: boolean
    pinned: boolean
    pinning: boolean
    exporting: boolean
    exportOpen: boolean
    onEdit: () => void
    onAsk: () => void
    onTask: () => void
    onPin: () => void
    onExport: (e: MouseEvent<HTMLButtonElement>) => void
    onDelete: () => void
    /** Opens the move and rename sheet. */
    onMove: () => void
    /** HQ Lite runs no chats and serves no export, so Ask HQ and Export are not there. */
    lite?: boolean
}

/** The note's actions in one row of chips: Edit first, then Ask HQ, Make a task, Pin, Export and Delete. */
export function NoteBar({ editing, pinned, pinning, exporting, exportOpen, onEdit, onAsk, onTask, onPin, onExport, onDelete, onMove, lite }: NoteBarProps) {
    return (
        <div className="a-chips an-bar" role="group" aria-label={t('notes_actions')}>
            <button type="button" className="a-btn compact" onClick={onEdit}>
                {editing ? <Eye className="a-ic" aria-hidden="true" /> : <Pencil className="a-ic" aria-hidden="true" />}
                {editing ? t('note_editor_view') : t('note_editor_edit')}
            </button>
            {!lite && (
                <button type="button" className="a-chip" onClick={onAsk}>
                    <MessageSquare className="a-ic xs" aria-hidden="true" />
                    {t('notes_ask_hq')}
                </button>
            )}
            <button type="button" className="a-chip" onClick={onTask}>
                <ListChecks className="a-ic xs" aria-hidden="true" />
                {t('notes_make_task')}
            </button>
            <button type="button" className="a-chip" aria-pressed={pinned} disabled={pinning} onClick={onPin}>
                {pinned ? <PinOff className="a-ic xs" aria-hidden="true" /> : <Pin className="a-ic xs" aria-hidden="true" />}
                {pinned ? t('pin_unpin') : t('notes_pin')}
            </button>
            {!lite && (
                <button
                    type="button"
                    className="a-chip"
                    aria-haspopup="menu"
                    aria-expanded={exportOpen}
                    aria-busy={exporting || undefined}
                    disabled={exporting}
                    onClick={onExport}
                >
                    <Download className="a-ic xs" aria-hidden="true" />
                    {exporting ? t('note_export_busy') : t('note_action_export')}
                </button>
            )}
            <button type="button" className="a-chip" onClick={onMove}>
                <FolderInput className="a-ic xs" aria-hidden="true" />
                {t('notes_move')}
            </button>
            <button type="button" className="a-chip" onClick={onDelete}>
                <Trash2 className="a-ic xs" aria-hidden="true" />
                {t('notes_delete')}
            </button>
        </div>
    )
}

interface NoteLayoutProps {
    filePath: string
    /** The folder's notes beside the open one, when the note has a folder. */
    list?: ReactNode
    side?: ReactNode
    sideOpen: boolean
    /** Where the panel docks beside the note, it can be folded away; its button then toggles that, and not the sheet. */
    sideHidden?: boolean
    docked?: boolean
    onToggleSide: () => void
    onMore: (e: MouseEvent<HTMLButtonElement>) => void
    bar?: ReactNode
    children: ReactNode
}

/** An open note: its head with More, the bar, the text, and About this note docked beside it. */
export function NoteLayout({ filePath, list, side, sideOpen, sideHidden = false, docked = false, onToggleSide, onMore, bar, children }: NoteLayoutProps) {
    return (
        <Panes
            list={list}
            showDetail
            side={side}
            sideOpen={sideOpen}
            sideHidden={sideHidden}
            resizeKey="notes"
            detailLabel={noteName(filePath)}
            detail={
                <>
                    <PaneHead title={noteName(filePath)} back={<BackLink path={filePath} />}>
                        {side !== undefined && (
                            <button
                                type="button"
                                className="a-ib"
                                aria-label={docked ? t(sideHidden ? 'note_about_show' : 'note_about_hide') : t('note_about_title')}
                                aria-expanded={docked ? !sideHidden : sideOpen}
                                onClick={onToggleSide}
                            >
                                <PanelRight className="a-ic" aria-hidden="true" />
                            </button>
                        )}
                        <button type="button" className="a-ib" aria-label={t('notes_more_for_note')} aria-haspopup="menu" onClick={onMore}>
                            <MoreHorizontal className="a-ic" aria-hidden="true" />
                        </button>
                    </PaneHead>
                    {bar}
                    {children}
                </>
            }
        />
    )
}

/** The notes before and after the open one in its folder, A to Z: reading through a folder, you move along it. */
export function SiblingLinks({ parent, entries, current }: { parent: string; entries: DirEntry[]; current: string }) {
    const { prev, next } = siblingsAround(entries, current)
    if (!prev && !next) return null
    const folder = noteName(parent)
    return (
        <nav className="an-sibs" aria-label={t('notes_siblings_label')}>
            {prev ? (
                <Link to="/notes/$" params={{ _splat: prev.path }} rel="prev" className="an-sib">
                    <span className="a-cap a-muted">{t('notes_previous_in', { folder })}</span>
                    <b>{noteName(prev.path)}</b>
                </Link>
            ) : (
                <span />
            )}
            {next ? (
                <Link to="/notes/$" params={{ _splat: next.path }} rel="next" className="an-sib an-sib-next">
                    <span className="a-cap a-muted">{t('notes_next_in', { folder })}</span>
                    <b>{noteName(next.path)}</b>
                </Link>
            ) : (
                <span />
            )}
        </nav>
    )
}
