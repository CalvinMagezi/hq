import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { ChevronDown, ChevronRight, ExternalLink } from 'lucide-react'
import { t, tn } from '~/strings'
import { getNote } from '~/lib/vaultApi'
import { stripFrontmatter } from '~/lib/noteConflict'
import type { ReplySource } from '~/lib/replySources'
import type { StepCredit } from '~/lib/stepCredits'
import { whatUsed, type UsedStep } from '~/lib/whatUsed'
import { MarkdownViewer } from '../MarkdownViewer'
import { Sheet } from '../ui/Sheet'
import { SourceIcon } from './ReplyExtras'

// A preview shows the start of a note, not all of it.
const PREVIEW_CHARS = 900
const KIND_LABEL = { note: 'chat_kind_note', file: 'chat_kind_file', web: 'chat_kind_web' } as const

interface Props {
  steps: UsedStep[]
  credits?: StepCredit[]
  onClose: () => void
}

/** What one reply used: the notes it read, the other sources, and its steps, seconds and cost. Opened from the link under the reply. */
export function WhatHqUsed({ steps, credits, onClose }: Props) {
  const used = whatUsed(steps, credits)
  const [open, setOpen] = useState<string | null>(null)
  const row = (s: ReplySource) => {
    const shown = open === s.ref
    const Chevron = shown ? ChevronDown : ChevronRight
    return (
      <li key={s.ref}>
        <button type="button" className="hq-ctx-row" aria-expanded={shown} onClick={() => setOpen(shown ? null : s.ref)}>
          <SourceIcon kind={s.kind} />
          <span className="hq-ctx-main">
            <b>{s.title}</b>
            <span className="a-cap a-muted">{t(KIND_LABEL[s.kind])}</span>
          </span>
          <Chevron className="a-ic sm" aria-hidden="true" />
        </button>
        {shown && <SourceDetail source={s} />}
      </li>
    )
  }
  return (
    <Sheet title={t('chat_what_used')} placement="side" onClose={onClose}>
      <div className="hq-ctx">
        {used.notes.length > 0 && (
          <section>
            <h3 className="a-grp">{t('chat_ctx_used')}</h3>
            <ul className="hq-ctx-list">{used.notes.map(row)}</ul>
          </section>
        )}
        <section>
          <h3 className="a-grp">{t('chat_ctx_sources')}</h3>
          {used.others.length > 0 ? <ul className="hq-ctx-list">{used.others.map(row)}</ul> : <p className="a-body-sm a-muted hq-ctx-none">{t('chat_ctx_none')}</p>}
        </section>
        <section>
          <h3 className="a-grp">{t('chat_ctx_this_reply')}</h3>
          <div className="a-chips">
            <span className="a-chip">{tn('chat_ctx_steps', used.steps)}</span>
            {used.seconds !== null && <span className="a-chip">{t('chat_ctx_seconds_done', { n: used.seconds })}</span>}
            {used.cost !== null && <span className="a-chip">{used.cost}</span>}
          </div>
        </section>
      </div>
    </Sheet>
  )
}

function SourceDetail({ source }: { source: ReplySource }) {
  const note = useQuery({
    queryKey: ['pane-note', source.ref],
    queryFn: () => getNote(source.ref),
    enabled: source.kind === 'note',
    retry: false,
  })
  const text = note.data ? stripFrontmatter(note.data.content).trim().slice(0, PREVIEW_CHARS) : ''
  return (
    <div className="hq-ctx-detail" role="group" aria-label={source.title}>
      <div className="hq-ctx-detail-head">
        {source.kind === 'note' && (
          <Link to="/notes/$" params={{ _splat: source.ref }} className="a-btn secondary compact">
            {t('chat_pane_open_vault')}
          </Link>
        )}
        {source.kind === 'web' && (
          <a href={source.ref} target="_blank" rel="noopener noreferrer" className="a-btn secondary compact">
            <ExternalLink className="a-ic xs" aria-hidden="true" />
            {t('chat_ctx_open_page')}
          </a>
        )}
      </div>
      {source.kind === 'file' && <p className="a-cap a-muted">{source.ref}</p>}
      {text && <MarkdownViewer content={text} bare />}
    </div>
  )
}
