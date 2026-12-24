import { Link } from '@tanstack/react-router'
import { FileText, Pin } from 'lucide-react'
import type { HqRead, PinnedNote } from '~/lib/vaultApi'
import { shortAge } from '~/lib/time'
import { t } from '~/strings'
import { PinnedCard } from './PinnedCard'
import { HQ_OWN_GROUP, TOP_GROUP, groupPins, suggestedPins, trustedPins, unlistedReads } from './pinGroups'
import { folderTrail, noteName } from './noteRows'
import { LoadFailed } from '~/components/ui/LoadFailed'
import './notes.css'

interface ViewProps {
  notes: PinnedNote[]
  /** Every pin HQ loads. Undefined from an HQ that does not report it: no marks then. */
  hqReads?: HqRead[]
  hqReadsCap?: number
  failed?: boolean
  loading?: boolean
  onRetry?: () => void
  onUnpin: (path: string) => void
  onKeepPin: (path: string) => void
  onNotNow: (path: string) => void
}

const groupTitle = (name: string) => (name === HQ_OWN_GROUP ? t('notes_pins_group_hq') : name === TOP_GROUP ? t('notes_pins_group_top') : name)

/** One pin as a row: the note, where it sits, whether HQ reads it, and Unpin. */
function PinRow({ note, onUnpin }: { note: PinnedNote; onUnpin: (path: string) => void }) {
  const trail = folderTrail(note.path)
  return (
    <div className="an-pin-row">
      <Link to="/notes/$" params={{ _splat: note.path }} className="a-row">
        <span className="a-av" aria-hidden="true">
          <FileText className="a-ic" />
        </span>
        <span className="a-row-main">
          <b>{note.title || noteName(note.path)}</b>
          <span className="a-body-sm a-muted">
            {[trail, note.updatedAt ? shortAge(note.updatedAt) : ''].filter(Boolean).join(' · ')}
            {note.hqReads && (
              <>
                {' · '}
                <span className="an-reads">{t('notes_pins_reads_tag')}</span>
              </>
            )}
          </span>
        </span>
      </Link>
      <button type="button" className="a-btn compact secondary" onClick={() => onUnpin(note.path)}>
        <Pin className="a-ic" aria-hidden="true" />
        {t('notes_pins_unpin')}
      </button>
    </div>
  )
}

/**
 * Every pin, grouped by its top project folder. Suggestions come first, each with Keep and Not
 * now. A line says how many of them HQ reads in a chat, and pins HQ reads from its own folders
 * (not in the notes list) close the page, so what HQ has in mind is all in one place.
 */
export function PinsPageView({ notes, hqReads, hqReadsCap, failed, loading, onRetry, onUnpin, onKeepPin, onNotNow }: ViewProps) {
  const suggested = suggestedPins(notes)
  const groups = groupPins(trustedPins(notes))
  const also = unlistedReads(hqReads)
  return (
    <div className="an-home" data-pins-page>
      {failed && (
        <LoadFailed text={t('notes_pins_load_failed')} onRetry={onRetry} />
      )}
      {hqReads && hqReadsCap !== undefined && (
        <p className="a-body-sm a-muted">{t('notes_pins_reads_line', { n: hqReads.length, cap: hqReadsCap })}</p>
      )}
      {loading && <p role="status" className="a-body-sm a-muted">{t('notes_pins_loading')}</p>}
      {notes.length === 0 && !failed && !loading && <p className="a-body-sm a-muted">{t('notes_no_pins')}</p>}
      {suggested.length > 0 && (
        <section aria-label={t('notes_pins_suggested_hd')}>
          <p className="a-grp">
            {t('notes_pins_suggested_hd')}
            <em className="a-count">{suggested.length}</em>
          </p>
          <div className="an-pins">
            {suggested.map((note) => (
              <PinnedCard key={note.path} note={note} onKeepPin={onKeepPin} onNotNow={onNotNow} />
            ))}
          </div>
        </section>
      )}
      {groups.map((g) => (
        <section key={g.name} aria-label={groupTitle(g.name)} className="an-pin-group">
          <p className="a-grp">
            {groupTitle(g.name)}
            <em className="a-count">{g.pins.length}</em>
          </p>
          <div className="an-rows">
            {g.pins.map((note) => (
              <PinRow key={note.path} note={note} onUnpin={onUnpin} />
            ))}
          </div>
        </section>
      ))}
      {also.length > 0 && (
        <section aria-label={t('notes_pins_also_hd')}>
          <p className="a-grp">
            {t('notes_pins_also_hd')}
            <em className="a-count">{also.length}</em>
          </p>
          <p className="a-body-sm a-muted">{t('notes_pins_also_hint')}</p>
          <ul className="l-stack a-body-sm">
            {also.map((r) => (
              <li key={r.path}>
                <b>{r.title || noteName(r.path)}</b> <span className="a-muted">{r.path}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}
