import { useEffect, useState } from 'react'
import { failWords } from '~/lib/failWords'
import { copiedOnScreen, unlockScreen } from '~/lib/screenApi'
import { t } from '~/strings'

/** Opening a locked computer, and bringing what was copied there to this device. */
export function ScreenExtras({ host, name, canCopy, canUnlock, onUnlocked }: { host: string; name: string; canCopy?: boolean; canUnlock?: boolean; onUnlocked: () => void }) {
  const [unlocking, setUnlocking] = useState(false)
  const [words, setWords] = useState<string | null>(null)
  const [copied, setCopied] = useState<{ text: string; cut: boolean } | null>(null)
  const [kept, setKept] = useState(false)

  useEffect(() => {
    setWords(null)
    setCopied(null)
  }, [host])

  if (!canCopy && !canUnlock) return null

  const unlock = async () => {
    setUnlocking(true)
    setWords(null)
    try {
      const out = await unlockScreen(host)
      setWords(t(out.was_locked ? 'screen_unlocked' : 'screen_not_locked'))
      onUnlocked()
    } catch (e) {
      setWords(failWords(e))
    } finally {
      setUnlocking(false)
    }
  }

  const fetchCopied = async () => {
    setWords(null)
    setKept(false)
    try {
      const got = await copiedOnScreen(host)
      setCopied(got.text ? got : null)
      if (!got.text) setWords(t('screen_copied_none'))
    } catch (e) {
      setCopied(null)
      setWords(failWords(e))
    }
  }

  // Not every browser lets a page write the clipboard: the box can still be held and copied.
  const keep = () => void navigator.clipboard?.writeText(copied?.text ?? '').then(() => setKept(true), () => {})

  return (
    <>
      <div className="hq-screen-extras">
        {canUnlock && (
          <button type="button" className="a-btn compact secondary" disabled={unlocking} onClick={() => void unlock()}>
            {t(unlocking ? 'screen_unlocking' : 'screen_unlock')}
          </button>
        )}
        {canCopy && (
          <button type="button" className="a-btn compact secondary" onClick={() => void fetchCopied()}>
            {t('screen_get_copied')}
          </button>
        )}
      </div>
      {words && (
        <p className="hq-screen-note a-body-sm" role="status">
          {words}
        </p>
      )}
      {copied && (
        <div className="hq-screen-copied">
          <textarea readOnly rows={3} value={copied.text} aria-label={t('screen_copied_label', { name })} />
          {copied.cut && <p className="hq-screen-note a-body-sm">{t('screen_copied_cut')}</p>}
          <div className="hq-screen-extras">
            <button type="button" className="a-btn compact" onClick={keep}>
              {t(kept ? 'screen_copied_kept' : 'screen_copied_keep')}
            </button>
            <button type="button" className="a-btn compact quiet" onClick={() => setCopied(null)}>
              {t('screen_copied_hide')}
            </button>
          </div>
        </div>
      )}
    </>
  )
}
