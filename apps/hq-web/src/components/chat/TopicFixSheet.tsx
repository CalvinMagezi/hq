import { useState } from 'react'
import { ChevronRight, GitMerge, ListChecks, Lock, Pencil, Trash2 } from 'lucide-react'
import { t } from '~/strings'
import { firstName, runAction } from '~/lib/topicActions'
import { topicsApi, type Topic, type TopicRef } from '~/lib/topicsApi'
import { Sheet } from '../ui/Sheet'
import { TopicPicker } from './TopicPicker'

interface Props {
  topic: Topic
  onClose: () => void
  /** The topic changed in place (renamed, kept open): refetch it. */
  onChanged: () => void
  /** The person wants to pick messages to move out; the pane starts picking. */
  onMovePick: () => void
  /** The topic is gone from here: removed, or merged into `into`, which opens in its place. */
  onGone: (into?: TopicRef) => void
}

type Step = 'list' | 'rename' | 'merge' | 'remove'

/** "Fix this topic" (T-Phone-Fix): the five things HQ's filing can be corrected with. Each is undoable from its toast. */
export function TopicFixSheet({ topic, onClose, onChanged, onMovePick, onGone }: Props) {
  const [step, setStep] = useState<Step>('list')
  const [name, setName] = useState(topic.name)
  const [busy, setBusy] = useState(false)

  const rename = async () => {
    const next = name.trim()
    if (next === '' || next === topic.name || busy) return
    setBusy(true)
    const out = await runAction(() => topicsApi.rename(topic.id, next), (r) => t('topic_done_rename', { name: firstName(r, next) }))
    setBusy(false)
    if (out.ok) {
      onChanged()
      onClose()
    }
  }

  const keepOpen = async () => {
    if (busy) return
    const on = !topic.keptOpen
    setBusy(true)
    const out = await runAction(() => topicsApi.keepOpen(topic.id, on), () => t(on ? 'topic_done_keep_on' : 'topic_done_keep_off', { name: topic.name }))
    setBusy(false)
    if (out.ok) onChanged()
  }

  const remove = async () => {
    if (busy) return
    setBusy(true)
    const out = await runAction(() => topicsApi.remove(topic.id), () => t('topic_done_remove', { name: topic.name }))
    setBusy(false)
    if (out.ok) {
      onGone()
      onClose()
    }
  }

  return (
    <Sheet title={t('topic_fix_title')} placement="bottom" onClose={onClose} busy={busy}>
      <div className="hq-fix">
        <p className="a-body-sm a-muted">{t('topic_fix_note')}</p>

        {step === 'list' && (
          <>
            <button type="button" className="a-row" onClick={() => setStep('rename')}>
              <Pencil className="a-ic sm" aria-hidden="true" />
              <span className="a-row-main">
                <b>{t('topic_fix_rename')}</b>
                <span className="a-cap a-muted">{t('topic_fix_rename_about')}</span>
              </span>
              <ChevronRight className="a-ic sm" aria-hidden="true" />
            </button>
            <button type="button" className="a-row" onClick={() => setStep('merge')}>
              <GitMerge className="a-ic sm" aria-hidden="true" />
              <span className="a-row-main">
                <b>{t('topic_fix_merge')}</b>
                <span className="a-cap a-muted">{t('topic_fix_merge_about')}</span>
              </span>
              <ChevronRight className="a-ic sm" aria-hidden="true" />
            </button>
            <button
              type="button"
              className="a-row"
              onClick={() => {
                onClose()
                onMovePick()
              }}
            >
              <ListChecks className="a-ic sm" aria-hidden="true" />
              <span className="a-row-main">
                <b>{t('topic_fix_move')}</b>
                <span className="a-cap a-muted">{t('topic_fix_move_about')}</span>
              </span>
              <ChevronRight className="a-ic sm" aria-hidden="true" />
            </button>
            <div className="a-row">
              <Lock className="a-ic sm" aria-hidden="true" />
              <span className="a-row-main" id="hq-fix-keep-label">
                <b>{t('topic_fix_keep')}</b>
                <span className="a-cap a-muted">{t('topic_fix_keep_about')}</span>
              </span>
              <button type="button" className="a-sw" role="switch" aria-checked={topic.keptOpen} aria-labelledby="hq-fix-keep-label" aria-busy={busy || undefined} disabled={busy} onClick={() => void keepOpen()} />
            </div>
            <button type="button" className="a-row hq-fix-danger" onClick={() => setStep('remove')}>
              <Trash2 className="a-ic sm" aria-hidden="true" />
              <span className="a-row-main">
                <b>{t('topic_fix_remove')}</b>
                <span className="a-cap a-muted">{t('topic_fix_remove_about')}</span>
              </span>
              <ChevronRight className="a-ic sm" aria-hidden="true" />
            </button>
          </>
        )}

        {step === 'rename' && (
          <form
            className="hq-fix-form"
            onSubmit={(e) => {
              e.preventDefault()
              void rename()
            }}
          >
            <label className="a-field">
              <span className="a-cap a-muted">{t('topic_fix_rename_label')}</span>
              <input className="a-input" type="text" value={name} maxLength={80} autoFocus data-autofocus onChange={(e) => setName(e.target.value)} />
            </label>
            <span className="a-cap a-muted">{t('topic_fix_rename_about')}</span>
            <div className="hq-fix-actions">
              <button type="button" className="a-btn quiet compact" onClick={() => setStep('list')}>
                {t('topic_fold_cancel')}
              </button>
              <button type="submit" className="a-btn primary compact" disabled={busy || name.trim() === '' || name.trim() === topic.name}>
                {t('topic_fix_save')}
              </button>
            </div>
          </form>
        )}

        {step === 'remove' && (
          <div className="hq-fix-form" role="alertdialog" aria-label={t('topic_fix_remove')}>
            <p className="a-body-sm">{t('topic_fix_remove_ask', { name: topic.name })}</p>
            <div className="hq-fix-actions">
              <button type="button" className="a-btn secondary compact" onClick={() => setStep('list')}>
                {t('topic_fix_remove_keep')}
              </button>
              <button type="button" className="a-btn danger compact" disabled={busy} onClick={() => void remove()}>
                {t('topic_fix_remove_do')}
              </button>
            </div>
          </div>
        )}
      </div>

      {step === 'merge' && (
        <TopicPicker
          title={t('topic_fix_merge_title', { name: topic.name })}
          exclude={[topic.id]}
          onClose={() => setStep('list')}
          onPick={(into) => {
            setBusy(true)
            void runAction(() => topicsApi.merge(topic.id, into.id), () => t('topic_done_merge', { name: into.name })).then((out) => {
              setBusy(false)
              if (out.ok) {
                onGone(into)
                onClose()
              } else setStep('list')
            })
          }}
        />
      )}
    </Sheet>
  )
}
