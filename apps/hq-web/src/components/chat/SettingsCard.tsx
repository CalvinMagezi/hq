import { useEffect, useRef, useState } from 'react'
import { Link } from '@tanstack/react-router'
import { Check, Minus, Plus } from 'lucide-react'
import {
  canStep,
  type CardRow,
  type CardUndo,
  type CardValue,
  moreTarget,
  readCard,
  sendChange,
  type SettingsCard as Card,
  staysOpen,
  stepped,
} from '~/lib/settingsCards'
import { SIGNATURE_CARD } from '~/lib/signature'
import { t } from '~/strings'
import { SignatureCard } from './SignatureCard'
import './chat.css'

type State =
  | { kind: 'loading' }
  | { kind: 'unreadable' }
  | { kind: 'shown'; card: Card; said?: 'moved' | 'failed'; busy?: boolean }
  | { kind: 'done'; card: Card; summary: string; undo?: CardUndo; busy?: boolean }

/** Cards only the phone holds the value of (`Home::Device` in crates/hq-core/src/settings_cards.rs). */
const PHONE_CARDS = new Set(['calendar'])

/**
 * A settings card under a reply. It reads the card from HQ every time it is drawn, so an old card shows what is true now. A tap changes
 * exactly one row and is the owner's approval; the card then collapses to one line with Undo. A row that moved on since the card was
 * read is refused by HQ, and the card shows itself again as it is.
 */
export function SettingsCard({ id, only }: { id: string; only?: string }) {
  // The signature is drawn, not picked from rows, so it has a card of its own.
  return id === SIGNATURE_CARD ? <SignatureCard /> : <RowsCard id={id} only={only} />
}

function RowsCard({ id, only }: { id: string; only?: string }) {
  const [state, setState] = useState<State>({ kind: 'loading' })
  const alive = useRef(true)

  useEffect(() => {
    alive.current = true
    void readCard(id).then((card) => {
      if (alive.current) setState(card ? { kind: 'shown', card } : { kind: 'unreadable' })
    })
    return () => {
      alive.current = false
    }
  }, [id])

  const change = async (card: Card, key: string, value: CardValue, expect: CardValue, undoing: boolean) => {
    setState((s) => (s.kind === 'shown' ? { ...s, busy: true, said: undefined } : s.kind === 'done' ? { ...s, busy: true } : s))
    const result = await sendChange(id, key, value, expect)
    if (!alive.current) return
    if (result.kind === 'moved') setState(result.card ? { kind: 'shown', card: result.card, said: 'moved' } : { kind: 'unreadable' })
    else if (result.kind === 'failed') setState({ kind: 'shown', card, said: 'failed' })
    else if (undoing) setState({ kind: 'shown', card: result.applied.card })
    else setState({ kind: 'done', card: result.applied.card, summary: result.applied.summary, undo: result.applied.undo })
  }

  const body = (card: Card, busy: boolean, said?: 'moved' | 'failed') => (
    <CardBody card={card} only={only} busy={busy} said={said} onChange={(row, value) => void change(card, row.key, value, row.value, false)} />
  )

  return (
    <section className="hq-scard a-card" aria-label={state.kind === 'shown' || state.kind === 'done' ? cardName(state.card, only) : undefined}>
      {state.kind === 'loading' && <p className="a-cap a-muted">{t('settings_card_loading')}</p>}
      {state.kind === 'unreadable' && <p className="a-cap a-muted">{t(PHONE_CARDS.has(id) ? 'settings_card_on_phone' : 'settings_card_unreadable')}</p>}
      {state.kind === 'shown' && body(state.card, !!state.busy, state.said)}
      {state.kind === 'done' && (
        <>
          <p className="hq-scard-done a-body-sm">
            <Check className="a-ic xs a-ok-t" aria-hidden="true" />
            <b>{state.summary}</b>
            {state.undo && (
              <button
                type="button"
                className="a-btn quiet compact"
                disabled={state.busy}
                onClick={() => state.undo && void change(state.card, state.undo.key, state.undo.value, state.undo.expect, true)}
              >
                {t('settings_card_undo')}
              </button>
            )}
          </p>
          {staysOpen(state.card) && body(state.card, !!state.busy)}
        </>
      )}
    </section>
  )
}

const cardName = (card: Card, only?: string) => (only ? card.rows.find((r) => r.key === only)?.label : undefined) ?? card.title

/** `only` is for a settings page that shows one row of a card: the page already has the title and is where "more" leads. */
export function CardBody({ card, only, busy, said, onChange }: { card: Card; only?: string; busy: boolean; said?: 'moved' | 'failed'; onChange: (row: CardRow, value: CardValue) => void }) {
  const more = only ? null : moreTarget(card.more)
  const rows = only ? card.rows.filter((r) => r.key === only) : card.rows
  return (
    <>
      {!only && <h4 className="hq-scard-title a-body-sm">{card.title}</h4>}
      {!only && card.note && <p className="a-cap a-muted">{card.note}</p>}
      {rows.map((row) => (
        <RowView key={row.key} row={row} busy={busy} onChange={(value) => onChange(row, value)} />
      ))}
      {said && <p className="a-cap a-muted" role="status">{t(said === 'moved' ? 'settings_card_moved_on' : 'settings_card_change_failed')}</p>}
      {more && (
        <Link to={more} className="a-link a-cap">
          {t('settings_card_more')}
        </Link>
      )}
    </>
  )
}

function RowView({ row, busy, onChange }: { row: CardRow; busy: boolean; onChange: (value: CardValue) => void }) {
  const labelId = `hq-scard-${row.key.replace(/[^a-z0-9]/gi, '-')}`
  const c = row.control
  return (
    <div className={c.type === 'choice' ? 'hq-scard-row pick' : 'hq-scard-row'}>
      <span className="hq-scard-label">
        <b id={labelId} className="a-body-sm">{row.label}</b>
        {row.detail && <i className="a-cap a-muted">{row.detail}</i>}
      </span>
      {c.type === 'switch' && (
        <button type="button" className="a-sw" role="switch" aria-checked={row.value === true} aria-labelledby={labelId} disabled={busy} onClick={() => onChange(row.value !== true)} />
      )}
      {c.type === 'choice' && (
        <div className="a-seg" role="group" aria-labelledby={labelId}>
          {c.options.map((o) => (
            <button key={o.value} type="button" className="a-seg-item" aria-pressed={row.value === o.value} disabled={busy} onClick={() => row.value !== o.value && onChange(o.value)}>
              {o.label}
            </button>
          ))}
        </div>
      )}
      {c.type === 'stepper' && typeof row.value === 'number' && (
        <span className="hq-scard-step" role="group" aria-labelledby={labelId}>
          <button type="button" className="a-ib sm" aria-label={t('settings_card_less')} disabled={busy || !canStep(c, row.value, false)} onClick={() => onChange(stepped(c, row.value as number, false))}>
            <Minus className="a-ic xs" aria-hidden="true" />
          </button>
          <span className="a-body-sm">{t('settings_card_amount', { value: row.value, unit: c.unit }).trim()}</span>
          <button type="button" className="a-ib sm" aria-label={t('settings_card_more_of')} disabled={busy || !canStep(c, row.value, true)} onClick={() => onChange(stepped(c, row.value as number, true))}>
            <Plus className="a-ic xs" aria-hidden="true" />
          </button>
        </span>
      )}
    </div>
  )
}
