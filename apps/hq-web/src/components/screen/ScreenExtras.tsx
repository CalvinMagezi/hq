import { useEffect, useState } from 'react'
import { failWords } from '~/lib/failWords'
import { copiedOnScreen, unlockScreen } from '~/lib/screenApi'
import { t } from '~/strings'

/** Opening a locked computer or phone with what is stored on it, and how that went. */
export function useUnlock(host: string, phone: string | undefined, onUnlocked: () => void) {
  const [busy, setBusy] = useState(false)
  const [words, setWords] = useState<string | null>(null)

  const unlock = async () => {
    setBusy(true)
    setWords(null)
    try {
      const out = await unlockScreen(host, phone)
      setWords(t(out.was_locked ? 'screen_unlocked' : 'screen_not_locked'))
      onUnlocked()
    } catch (e) {
      setWords(failWords(e))
    } finally {
      setBusy(false)
    }
  }

  return { busy, words, unlock: () => void unlock() }
}

/** The unlock button where there is no phone bar to hold it, and bringing what was copied on a computer to this device. */
export function ScreenExtras({ host, name, canCopy, unlock, lock }: { host: string; name: string; canCopy?: boolean; unlock?: { busy: boolean; unlock: () => void }; lock?: () => void }) {
  const [words, setWords] = useState<string | null>(null)
  const [copied, setCopied] = useState<{ text: string; cut: boolean } | null>(null)
  const [kept, setKept] = useState(false)

  useEffect(() => {
    setWords(null)
    setCopied(null)
  }, [host])

  if (!canCopy && !unlock) return null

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
        {unlock && (
          <button type="button" className="a-btn compact secondary" disabled={unlock.busy} onClick={unlock.unlock}>
            {t(unlock.busy ? 'screen_unlocking' : 'screen_unlock')}
          </button>
        )}
        {lock && (
          <button type="button" className="a-btn compact secondary" onClick={lock}>
            {t('screen_key_lock')}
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
