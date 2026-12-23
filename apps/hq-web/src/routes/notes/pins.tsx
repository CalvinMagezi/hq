import { createFileRoute } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { togglePinNote } from '~/lib/vaultApi'
import { pinnedNotesQuery } from '~/lib/queries'
import { toastAlert } from '~/lib/toast'
import { Panes, PaneHead } from '~/components/ui/Panes'
import { BackLink } from '~/components/vault/NoteViews'
import { PinsPageView } from '~/components/vault/PinsPage'
import { t } from '~/strings'
import '~/components/vault/notes.css'

export const Route = createFileRoute('/notes/pins')({
    component: PinsPage,
    ssr: false,
})

/** All pins, grouped, with Unpin and the suggested-pin Keep / Not now. */
function PinsPage() {
    const q = useQuery(pinnedNotesQuery)
    const change = (path: string, pin: boolean) =>
        void togglePinNote(path, pin)
            .then(() => q.refetch())
            .catch(() => toastAlert(t('notes_pins_unpin_failed')))
    return (
        <Panes
            detailLabel={t('notes_pins_page')}
            detail={
                <>
                    <PaneHead title={t('notes_pins_page')} back={<BackLink path="Notebooks" />} />
                    <PinsPageView
                        notes={q.data?.notes ?? []}
                        hqReads={q.data?.hqReads}
                        hqReadsCap={q.data?.hqReadsCap}
                        failed={q.isError && !q.data}
                        loading={q.isPending}
                        onRetry={() => void q.refetch()}
                        onUnpin={(path) => change(path, false)}
                        onKeepPin={(path) => change(path, true)}
                        onNotNow={(path) => change(path, false)}
                    />
                </>
            }
        />
    )
}
