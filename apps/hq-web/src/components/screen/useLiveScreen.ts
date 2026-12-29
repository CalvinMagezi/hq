// The live picture of one screen on a canvas: asks, paints what changed, and waits as long as the data allows before
// asking again. The Screen page and the card that watches HQ both use it.
import { useEffect, useRef, useState, type RefObject } from 'react'
import { failWords } from '~/lib/failWords'
import { lookAtScreen } from '~/lib/screenApi'
import { gapMs, lookSize, paint, receivedBytes, WAIT_MS } from '~/lib/screenLive'

/** How long a hidden page waits between checks, and how long after a failure the next look comes. */
const HIDDEN_MS = 1200
const RETRY_MS = 4000

export interface LiveScreenAsk {
  host: string
  phone?: string
  display?: number
  zoomed: boolean
  saver: boolean
}

export function useLiveScreen(
  { host, phone, display, zoomed, saver }: LiveScreenAsk,
  stage: RefObject<HTMLElement | null>,
  image: RefObject<HTMLCanvasElement | null>,
  /** Ask for nothing: every look wakes a phone, which would light one that was just locked. */
  paused = false,
) {
  const [seen, setSeen] = useState(false)
  /** Bytes of picture received since this screen was opened. */
  const [received, setReceived] = useState(0)
  /** Width over height of what is shown. */
  const [shape, setShape] = useState(1)
  const [failure, setFailure] = useState<string | null>(null)
  /** Ends the wait before the next look, so the result of a click shows at once. */
  const poke = useRef<() => void>(() => {})

  useEffect(() => {
    if (paused) return
    let alive = true
    let since: string | undefined
    let timer: number | undefined
    let wake: (() => void) | null = null
    let poked = false
    poke.current = () => {
      poked = true
      wake?.()
    }
    const pause = (ms: number) => {
      return new Promise<void>((done) => {
        wake = () => {
          window.clearTimeout(timer)
          wake = null
          done()
        }
        timer = window.setTimeout(wake, ms)
      })
    }
    void (async () => {
      while (alive) {
        // Nobody is looking: ask for nothing, so the computer and the connection rest.
        if (document.hidden) {
          await pause(HIDDEN_MS)
          continue
        }
        poked = false
        try {
          const width = (stage.current?.clientWidth ?? 800) * window.devicePixelRatio
          const got = await lookAtScreen(host, { phone, display, ...lookSize(width, zoomed, saver), since, patches: true, wait_ms: WAIT_MS })
          if (!alive) return
          const canvas = image.current
          const painted = canvas ? await paint(canvas, got) : false
          if (!alive) return
          // Parts that did not fit what is there: ask for the whole picture.
          since = painted ? got.etag : undefined
          if (painted) {
            setSeen(true)
            setShape(got.width / got.height)
          }
          const bytes = receivedBytes(got)
          if (bytes > 0) setReceived((n) => n + bytes)
          setFailure(null)
          if (!poked) await pause(gapMs(got, saver, bytes))
        } catch (e) {
          if (!alive) return
          setFailure(failWords(e))
          await pause(RETRY_MS)
        }
      }
    })()
    return () => {
      alive = false
      wake?.()
    }
  }, [host, phone, display, zoomed, saver, stage, image, paused])

  return { seen, received, shape, failure, setFailure, poke }
}
