import { useEffect, useRef, useState } from 'react'
import { hqFetch } from '~/lib/hqAuth'
import { modelView } from '~/lib/modelView'
import { modelMeshUrl } from '~/lib/suiteApi'
import { t } from '~/strings'

const START = { yaw: -35, pitch: 25 }
/** Degrees turned by dragging across the whole view. */
const SWEEP = 270
const KEY_STEP = 15
/** Pixels drawn per CSS pixel at most, to keep a dense phone screen cheap. */
const MAX_DENSITY = 2

/** A model the owner turns by dragging or with the arrow keys. */
export function ModelTurn({ path, n }: { path: string; n: number }) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const angle = useRef(START)
  const view = useRef<ReturnType<typeof modelView>>(null)
  const last = useRef({ x: 0, y: 0 })
  const [failed, setFailed] = useState(false)

  const turn = (dYaw: number, dPitch: number) => {
    const pitch = Math.max(-90, Math.min(90, angle.current.pitch + dPitch))
    angle.current = { yaw: angle.current.yaw + dYaw, pitch }
    view.current?.draw(angle.current.yaw, angle.current.pitch)
  }

  useEffect(() => {
    let live = true
    hqFetch(modelMeshUrl(path, n))
      .then((res) => (res.ok ? res.arrayBuffer() : Promise.reject(new Error(String(res.status)))))
      .then((mesh) => {
        const el = canvas.current
        if (!live || !el) return
        const side = Math.round(el.clientWidth * Math.min(window.devicePixelRatio, MAX_DENSITY))
        el.width = side
        el.height = side
        view.current = modelView(el, mesh)
        if (!view.current) setFailed(true)
        turn(0, 0)
      })
      .catch(() => live && setFailed(true))
    return () => {
      live = false
      view.current?.close()
      view.current = null
    }
  }, [path, n])

  return failed ? (
    <p className="a-body-sm a-muted">{t('pages_turn_failed')}</p>
  ) : (
    <canvas
      ref={canvas}
      className="an-model"
      tabIndex={0}
      role="img"
      aria-label={t('pages_turn_hint')}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId)
        last.current = { x: e.clientX, y: e.clientY }
      }}
      onPointerMove={(e) => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) return
        const perPixel = SWEEP / e.currentTarget.clientWidth
        turn((e.clientX - last.current.x) * perPixel, (e.clientY - last.current.y) * perPixel)
        last.current = { x: e.clientX, y: e.clientY }
      }}
      onKeyDown={(e) => {
        const step = { ArrowLeft: [-KEY_STEP, 0], ArrowRight: [KEY_STEP, 0], ArrowUp: [0, -KEY_STEP], ArrowDown: [0, KEY_STEP] }[e.key]
        if (!step) return
        e.preventDefault()
        turn(step[0], step[1])
      }}
    />
  )
}
