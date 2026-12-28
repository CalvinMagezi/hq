// How the picture sits on its stage: how big it is, how far it is zoomed, and where it has been pushed to.
// No page and no state, so it can be tested.

export interface Size {
  width: number
  height: number
}

export interface View {
  zoom: number
  x: number
  y: number
}

export const FIT: View = { zoom: 1, x: 0, y: 0 }

/** The most a picture is zoomed. A phone shows a wide computer screen small, so it needs more. */
export const MAX_ZOOM = 5
export const TOUCH_MAX_ZOOM = 8

/**
 * Keeps the picture on the stage: a side bigger than the stage covers it and cannot be pushed off,
 * and a smaller one sits in the middle.
 */
export function clampView(view: View, stage: Size, picture: Size, most = MAX_ZOOM): View {
  const zoom = Math.min(most, Math.max(1, view.zoom))
  const place = (v: number, room: number, size: number) => (size * zoom <= room ? (room - size * zoom) / 2 : Math.min(0, Math.max(room - size * zoom, v)))
  return { zoom, x: place(view.x, stage.width, picture.width), y: place(view.y, stage.height, picture.height) }
}

/** The biggest the whole picture can be on the stage. `shape` is its width over its height. */
export function fitSize(stage: Size, shape: number): Size {
  if (stage.width <= 0 || stage.height <= 0 || shape <= 0) return { width: 0, height: 0 }
  const width = Math.min(stage.width, stage.height * shape)
  return { width, height: width / shape }
}

/** The view at `zoom` with one spot of the picture (fractions of it) as near the middle as it can be. */
export function viewOn(spot: { x: number; y: number }, zoom: number, stage: Size, picture: Size, most = MAX_ZOOM): View {
  const z = Math.min(most, Math.max(1, zoom))
  return clampView({ zoom: z, x: stage.width / 2 - spot.x * picture.width * z, y: stage.height / 2 - spot.y * picture.height * z }, stage, picture, most)
}

/** The zoom at which the picture fills the stage's height or width, whichever it was short of. */
export function fillZoom(stage: Size, picture: Size): number {
  if (picture.width <= 0 || picture.height <= 0) return 1
  return Math.max(1, stage.width / picture.width, stage.height / picture.height)
}
