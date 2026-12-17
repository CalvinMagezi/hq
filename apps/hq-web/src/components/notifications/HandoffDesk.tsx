import { useEffect, useState } from 'react'
import { fetchHandoffs, fileSafeHandoffs, type NotificationItem } from '~/lib/notificationsApi'
import { t, tn } from '~/strings'

/**
 * Above the requests, when two or more finished pieces of work wait: one button files the ones that are safe
 * together (new notes from work that read nothing outside). Each still has its own card below, with its
 * assumptions, and anything that replaces a note or read outside text keeps waiting for its own look.
 */
export function HandoffDesk({ items, onDone }: { items: NotificationItem[]; onDone: () => void }) {
  const [safe, setSafe] = useState(0)
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const ids = items.map((n) => n.id).join(',')
  useEffect(() => {
    let live = true
    fetchHandoffs()
      .then((all) => {
        if (!live) return
        const shown = new Set(ids.split(','))
        setSafe(all.filter((h) => h.item_id && shown.has(h.item_id) && !h.tainted && !h.replace && h.kind !== 'email').length)
      })
      .catch(() => live && setSafe(0))
    return () => {
      live = false
    }
  }, [ids])
  if (safe < 2 && !note) return null
  const fileAll = async () => {
    setBusy(true)
    try {
      const r = await fileSafeHandoffs()
      setNote(r.failed > 0 ? t('handoff_desk_partial', { n: String(r.filed), failed: String(r.failed) }) : tn('handoff_desk_done', r.filed))
      onDone()
    } catch {
      setNote(t('handoff_desk_failed'))
    } finally {
      setBusy(false)
    }
  }
  return (
    <section className="a-card needs" aria-label={t('handoff_desk_title')}>
      <div className="a-card-head">
        <b>{note ? t('handoff_desk_title') : tn('handoff_desk_waiting', safe)}</b>
      </div>
      <span className="a-muted">{note ?? t('handoff_desk_body')}</span>
      {!note && (
        <div className="a-card-actions">
          <button type="button" className="a-btn secondary" disabled={busy} onClick={() => void fileAll()}>
            {t('handoff_desk_file_all', { n: String(safe) })}
          </button>
        </div>
      )}
    </section>
  )
}
