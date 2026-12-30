import { useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { KeyRound } from 'lucide-react'
import { t } from '~/strings'
import {
  forgetKibiinaWords,
  KIBIINA_WORDS_KEY,
  showKibiinaWords,
  type KibiinaWordsWaiting,
} from '~/lib/kibiinaApi'

/**
 * The words of a circle HQ just started. They are fetched only when the owner asks to see them,
 * held in this component's state, and dropped on Hide, on "I wrote them down" or when the card goes.
 */
export function KibiinaWordsCard({ waiting }: { waiting: KibiinaWordsWaiting }) {
  const client = useQueryClient()
  const [words, setWords] = useState<string[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)

  const run = async (step: { (): Promise<void> }) => {
    setBusy(true)
    setFailed(false)
    try {
      await step()
    } catch {
      setFailed(true)
    } finally {
      setBusy(false)
    }
  }

  const show = () => run(async () => setWords(await showKibiinaWords()))
  const done = () =>
    run(async () => {
      await forgetKibiinaWords()
      setWords(null)
      client.setQueryData(KIBIINA_WORDS_KEY, null)
    })

  const title = t('kibiina_words_title', { circle: waiting.circle })
  return (
    <section className="a-card" data-testid="kibiina-words" aria-label={title}>
      <p className="flex items-center gap-2">
        <KeyRound className="a-ic sm" aria-hidden="true" />
        <b>{title}</b>
      </p>
      <p className="text-xs break-words">{t('kibiina_words_body', { computer: waiting.computer })}</p>
      <p className="text-xs a-muted">{t('kibiina_words_kept')}</p>
      {words && (
        <ol className="list-decimal pl-6 select-text" data-testid="kibiina-words-list">
          {words.map((word, i) => (
            <li key={i}>{word}</li>
          ))}
        </ol>
      )}
      {failed && (
        <p role="alert" className="text-xs">
          {t('kibiina_words_failed')}
        </p>
      )}
      <div className="flex justify-end gap-2">
        {words ? (
          <>
            <button type="button" className="a-btn secondary" onClick={() => setWords(null)}>
              {t('kibiina_words_hide')}
            </button>
            <button type="button" className="a-btn" disabled={busy} onClick={() => void done()}>
              {t('kibiina_words_done')}
            </button>
          </>
        ) : (
          <button type="button" className="a-btn" disabled={busy} onClick={() => void show()}>
            {t('kibiina_words_show')}
          </button>
        )}
      </div>
    </section>
  )
}
