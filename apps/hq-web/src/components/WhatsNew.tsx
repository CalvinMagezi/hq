import { useEffect, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Sheet } from '~/components/ui/Sheet'
import { lockWasSet, onUnlockChange, unlockToken } from '~/lib/appLock'
import { t, type StringKey } from '~/strings'
import {
  POPUP_LINES,
  fetchWhatsNew,
  groupByArea,
  limitLines,
  popupOnOpen,
  readSeen,
  writeSeen,
  type WhatsNewArea,
  type WhatsNewDoc,
  type WhatsNewRelease,
} from '~/lib/whatsNew'

const AREA_WORDS: Record<WhatsNewArea, StringKey> = {
  phone: 'wn_group_phone',
  desktop: 'wn_group_desktop',
  engine: 'wn_group_engine',
  hq: 'wn_group_hq',
}

/** "9 Dec" from the file's `YYYY-MM-DD`; the file's own text when it is not a date. */
function shortDate(day: string): string {
  const d = new Date(`${day}T12:00:00`)
  return Number.isNaN(d.getTime()) ? day : d.toLocaleDateString(undefined, { day: 'numeric', month: 'short' })
}

/** The list scrolls inside the sheet, so the button under it never leaves the screen. */
const LIST = 'flex flex-col gap-4 overflow-y-auto max-h-[55vh]'

function Lines({ releases, limit }: { releases: WhatsNewRelease[]; limit?: number }) {
  const all = groupByArea(releases)
  const { groups, left } = limit === undefined ? { groups: all, left: 0 } : limitLines(all, limit)
  return (
    <>
      {groups.map((g) => (
        <section key={g.area} className="flex flex-col gap-1">
          <h3 className="a-h3">{t(AREA_WORDS[g.area])}</h3>
          <ul className="a-body flex flex-col gap-1">
            {g.lines.map((l) => (
              <li key={l.text}>{l.text}</li>
            ))}
          </ul>
        </section>
      ))}
      {left > 0 && <p className="a-muted">{t('wn_more', { n: left })}</p>}
    </>
  )
}

/** Once after an update: what is new since the last build this browser's person closed the list for. */
export function WhatsNewPopup() {
  const [shown, setShown] = useState<{ build: number; releases: WhatsNewRelease[] } | null>(null)
  useEffect(() => {
    const ctl = new AbortController()
    let done = false
    const check = () => {
      // A locked app shows nothing until the PIN is typed; the list is looked at again then.
      if (done || (lockWasSet() && !unlockToken())) return
      done = true
      void fetchWhatsNew(ctl.signal).then((doc) => {
        if (!doc) return
        const { show, record } = popupOnOpen(doc, readSeen())
        if (record !== null) writeSeen(record)
        if (show.length > 0) setShown({ build: doc.build, releases: show })
      })
    }
    check()
    const stop = onUnlockChange(check)
    return () => {
      ctl.abort()
      stop()
    }
  }, [])
  if (!shown) return null
  const close = () => {
    writeSeen(shown.build)
    setShown(null)
  }
  return (
    <Sheet
      title={t('wn_title')}
      onClose={close}
      footer={
        <button type="button" className="a-btn" onClick={close}>
          {t('wn_got_it')}
        </button>
      }
    >
      <p className="a-muted">{t('wn_updated', { build: shown.build })}</p>
      <div className={LIST}>
        <Lines releases={shown.releases} limit={POPUP_LINES} />
      </div>
    </Sheet>
  )
}

/** Every recent release, newest first, each under its build and date. */
function AllReleases({ doc }: { doc: WhatsNewDoc }) {
  const releases = doc.releases.filter((r) => r.entries.length > 0)
  return (
    <div className={LIST}>
      {releases.map((r) => (
        <section key={r.build} className="flex flex-col gap-2">
          <h3 className="a-h3">{t('wn_release_line', { build: r.build, date: shortDate(r.date) })}</h3>
          <Lines releases={[r]} />
        </section>
      ))}
    </div>
  )
}

/** Settings › Install and version: the same list again, whenever it is wanted. */
export function WhatsNewCard() {
  const [open, setOpen] = useState(false)
  const doc = useQuery({ queryKey: ['whats-new'], queryFn: ({ signal }) => fetchWhatsNew(signal), staleTime: 60_000 }).data
  const has = !!doc && doc.releases.some((r) => r.entries.length > 0)
  return (
    <div className="a-card">
      <b>{t('wn_row_title')}</b>
      <span className="a-muted">{t(has || doc === undefined ? 'wn_row_body' : 'wn_row_none')}</span>
      {has && (
        <button type="button" className="a-btn secondary" onClick={() => setOpen(true)}>
          {t('wn_row_act')}
        </button>
      )}
      {open && doc && (
        <Sheet
          title={t('wn_title')}
          onClose={() => setOpen(false)}
          footer={
            <button type="button" className="a-btn" onClick={() => setOpen(false)}>
              {t('wn_got_it')}
            </button>
          }
        >
          <AllReleases doc={doc} />
        </Sheet>
      )}
    </div>
  )
}

