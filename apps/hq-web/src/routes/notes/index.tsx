import { createFileRoute, Link, useNavigate } from '@tanstack/react-router'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Search, Trash2, Waypoints } from 'lucide-react'
import { type NoteTreeNode, type PinnedNote, type RecentFile, type VaultSignals } from '~/lib/vaultApi'
import { noteTreeQuery, pinnedNotesQuery, vaultSignalsQuery } from '~/lib/queries'
import { sectionState, type SectionState } from '~/lib/homeSections'
import { Panes, PaneHead } from '~/components/ui/Panes'
import { HomeSections } from '~/components/vault/HomeSections'
import { OpenMattersRow } from '~/components/vault/OpenMattersRow'
import { VaultHealthCard } from '~/components/vault/VaultHealthCard'
import { TopicsRow } from '~/components/vault/TopicsRow'
import { StarredRow } from '~/components/vault/StarredRow'
import { topFolders } from '~/components/vault/noteRows'
import { useEdition } from '~/lib/edition'
import { openNewMeeting } from '~/lib/newMeeting'
import { useVaultTopicsOn } from '~/lib/vaultTopics'
import { t } from '~/strings'
import { useKeyWords } from '~/lib/keyWords'
import '~/components/vault/notes.css'

export const Route = createFileRoute('/notes/')({
    component: VaultHome,
    // Data comes from the saved copy first, then the Rust API, so render client-side.
    ssr: false,
})

const NOTEBOOKS = 'Notebooks'

const openSearch = () => window.dispatchEvent(new CustomEvent('hq:open-search', { detail: { scope: 'notes' } }))
const openNewNote = () => window.dispatchEvent(new Event('hq:open-quick-note'))

interface NotesHomeViewProps {
    pinned: SectionState<PinnedNote>
    recent: SectionState<RecentFile>
    folders: NoteTreeNode[]
    onRetryPinned: () => void
    onRetryRecent: () => void
    /** Short rows above the sections (starred messages, note check, open matters). */
    intro?: React.ReactNode
    /** The way to the Trash, passed in because it needs the router. */
    trashLink?: React.ReactNode
    /** The way to the Graph, passed in for the same reason. */
    graphLink?: React.ReactNode
    /** The topics worked on lately: a row under the search, shown with chat and Topics on. */
    topicsRow?: React.ReactNode
    /** The search line also names #tag, when topics are on. */
    tagHint?: boolean
    /** Starts the note of the meeting on now; absent where there is no calendar. */
    onNewMeeting?: () => void
}

/** Notes home: find, the folders to open, a few short rows, a row of pins, what changed lately. */
export function NotesHomeView({ pinned, recent, folders, onRetryPinned, onRetryRecent, intro, trashLink, graphLink, topicsRow, tagHint, onNewMeeting }: NotesHomeViewProps) {
    const keys = useKeyWords()
    return (
        <Panes
            detailLabel={t('notes_your_notes')}
            detail={
                <>
                    <PaneHead title={t('notes_your_notes')} className="an-home-head">
                        {graphLink}
                        {trashLink}
                        {onNewMeeting && (
                            <button type="button" className="a-btn compact secondary" onClick={onNewMeeting}>
                                {t('notes_new_meeting')}
                            </button>
                        )}
                        <button type="button" className="a-btn compact" onClick={openNewNote} title={keys(t('notes_new_note_key'))}>
                            <Plus className="a-ic" aria-hidden="true" />
                            {t('notes_new_note')}
                            <kbd className="a-kbd an-kbd">{keys(t('notes_new_note_key'))}</kbd>
                        </button>
                    </PaneHead>
                    <div className="an-home">
                        <button type="button" className="a-input an-findpill" onClick={openSearch}>
                            <Search className="a-ic" aria-hidden="true" />
                            <span>{t(tagHint ? 'notes_search_your_notes_tag' : 'notes_search_your_notes')}</span>
                            <kbd className="a-kbd">{keys(t('search_kbd'))}</kbd>
                        </button>
                        {topicsRow}
                        {folders.length > 0 && (
                            <div className="a-chips" role="group" aria-label={t('notes_folders')}>
                                {folders.map((f) => (
                                    <Link key={f.path} to="/notes/$" params={{ _splat: f.path }} className="a-chip">
                                        {f.name}
                                    </Link>
                                ))}
                            </div>
                        )}
                        {intro}
                        <HomeSections
                            pinned={pinned}
                            recent={recent}
                            onRetryPinned={onRetryPinned}
                            onRetryRecent={onRetryRecent}
                        />
                    </div>
                </>
            }
        />
    )
}

const EMPTY_SIGNALS: VaultSignals = { recent: [], work: [], review: [], activity: [] }

function VaultHome() {
    const topicsOn = useVaultTopicsOn()
    const navigate = useNavigate()
    const queryClient = useQueryClient()
    const lite = useEdition() === 'lite'
    const signalsQuery = useQuery(vaultSignalsQuery)
    const pinnedQuery = useQuery({ ...pinnedNotesQuery, select: (d) => d.notes })
    const tree = useQuery(noteTreeQuery(NOTEBOOKS))
    const signals = signalsQuery.data ?? EMPTY_SIGNALS

    return (
        <NotesHomeView
            pinned={sectionState(pinnedQuery)}
            recent={sectionState({ ...signalsQuery, data: signals.recent })}
            folders={topFolders(tree.data?.tree)}
            onRetryPinned={() => pinnedQuery.refetch()}
            onRetryRecent={() => signalsQuery.refetch()}
            topicsRow={<TopicsRow />}
            tagHint={topicsOn}
            onNewMeeting={lite ? undefined : () => void openNewMeeting(navigate, queryClient)}
            graphLink={
                // Lite has no tasks to draw and does not serve the graph.
                lite ? undefined : (
                    <Link to="/graph" className="a-btn compact secondary" aria-label={t('graph_title')}>
                        <Waypoints className="a-ic" aria-hidden="true" />
                        <span className="an-head-lbl">{t('graph_title')}</span>
                    </Link>
                )
            }
            trashLink={
                <Link to="/notes/trash" className="a-btn compact secondary">
                    <Trash2 className="a-ic" aria-hidden="true" />
                    <span className="an-head-lbl">{t('notes_trash')}</span>
                </Link>
            }
            intro={
                <>
                    <StarredRow />
                    <OpenMattersRow />
                    <VaultHealthCard compact />
                </>
            }
        />
    )
}
