import { useEffect, useRef, useState, type PointerEvent } from 'react'
import {
  inkBox,
  PAD,
  padPoint,
  type Point,
  readSignature,
  removeSignature,
  savePhoto,
  saveStrokes,
  type Signature,
  strokePath,
} from '~/lib/signature'
import { t } from '~/strings'

/** What a button does: it answers with what is saved afterwards. */
interface Work {
  (): Promise<Signature | null | void>
}

type State = { kind: 'loading' } | { kind: 'unreadable' } | { kind: 'draw' } | { kind: 'saved'; signature: Signature }

/** The signature pad under a reply: draw it or give a photo of it once, and HQ signs forms with it when asked. */
export function SignatureCard() {
  const [state, setState] = useState<State>({ kind: 'loading' })
  const [strokes, setStrokes] = useState<Point[][]>([])
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string>()
  const drawing = useRef(false)
  const alive = useRef(true)
  const picker = useRef<HTMLInputElement>(null)

  useEffect(() => {
    alive.current = true
    readSignature().then(
      (signature) => alive.current && setState(signature ? { kind: 'saved', signature } : { kind: 'draw' }),
      () => alive.current && setState({ kind: 'unreadable' }),
    )
    return () => {
      alive.current = false
    }
  }, [])

  const run = async (work: Work) => {
    setBusy(true)
    setProblem(undefined)
    try {
      const signature = await work()
      if (!alive.current) return
      setStrokes([])
      setState(signature ? { kind: 'saved', signature } : { kind: 'draw' })
    } catch (e) {
      if (alive.current) setProblem(e instanceof Error ? e.message : String(e))
    } finally {
      if (alive.current) setBusy(false)
    }
  }

  const at = (e: PointerEvent<SVGSVGElement>) => padPoint(e.clientX, e.clientY, e.currentTarget.getBoundingClientRect())

  return (
    <section className="hq-scard a-card" aria-label={t('signature_card_title')}>
      <h4 className="hq-scard-title a-body-sm">{t('signature_card_title')}</h4>
      {state.kind === 'loading' && <p className="a-cap a-muted">{t('settings_card_loading')}</p>}
      {state.kind === 'unreadable' && <p className="a-cap a-muted">{t('settings_card_unreadable')}</p>}
      {state.kind === 'saved' && (
        <>
          <p className="a-cap a-muted">{t('signature_card_saved')}</p>
          <div className="hq-sign-paper">
            {state.signature.kind === 'image' ? (
              <img src={`data:image/png;base64,${state.signature.png}`} alt={t('signature_card_picture')} />
            ) : (
              <svg viewBox={inkBox(state.signature.strokes)} role="img" aria-label={t('signature_card_picture')}>
                {state.signature.strokes.map((s, i) => (
                  <path key={i} d={strokePath(s)} />
                ))}
              </svg>
            )}
          </div>
          <div className="hq-sign-actions">
            <button type="button" className="a-btn quiet compact" disabled={busy} onClick={() => setState({ kind: 'draw' })}>
              {t('signature_card_again')}
            </button>
            <button type="button" className="a-btn quiet compact" disabled={busy} onClick={() => void run(removeSignature)}>
              {t('signature_card_remove')}
            </button>
          </div>
        </>
      )}
      {state.kind === 'draw' && (
        <>
          <p className="a-cap a-muted">{t('signature_card_how')}</p>
          <svg
            className="hq-sign-paper hq-sign-pad"
            viewBox={`0 0 ${PAD.width} ${PAD.height}`}
            role="img"
            aria-label={t('signature_card_pad')}
            onPointerDown={(e) => {
              if (e.button !== 0 || busy) return
              e.currentTarget.setPointerCapture(e.pointerId)
              drawing.current = true
              const p = at(e)
              setStrokes((all) => [...all, [p]])
            }}
            onPointerMove={(e) => {
              if (!drawing.current) return
              const p = at(e)
              setStrokes((all) => [...all.slice(0, -1), [...(all[all.length - 1] ?? []), p]])
            }}
            onPointerUp={() => (drawing.current = false)}
            onPointerCancel={() => (drawing.current = false)}
          >
            {strokes.map((s, i) => (
              <path key={i} d={strokePath(s)} />
            ))}
          </svg>
          <div className="hq-sign-actions">
            <button type="button" className="a-btn compact" disabled={busy || strokes.length === 0} onClick={() => void run(() => saveStrokes(strokes))}>
              {t('signature_card_save')}
            </button>
            <button type="button" className="a-btn quiet compact" disabled={busy || strokes.length === 0} onClick={() => setStrokes([])}>
              {t('signature_card_clear')}
            </button>
            <button type="button" className="a-btn quiet compact" disabled={busy} onClick={() => picker.current?.click()}>
              {t('signature_card_photo')}
            </button>
            <input
              ref={picker}
              type="file"
              accept="image/png,image/jpeg,image/webp"
              hidden
              onChange={(e) => {
                const file = e.target.files?.[0]
                e.target.value = ''
                if (file) void run(() => savePhoto(file))
              }}
            />
          </div>
        </>
      )}
      {problem && <p className="a-cap a-muted" role="alert">{t('signature_card_failed', { reason: problem })}</p>}
    </section>
  )
}
