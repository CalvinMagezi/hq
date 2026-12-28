import { describe, expect, test } from 'bun:test'
import { clampView, fillZoom, fitSize, viewOn } from './screenView'

const stage = { width: 400, height: 600 }

describe('the picture on its stage', () => {
  test('a wide screen fits by width, a tall one by height', () => {
    expect(fitSize(stage, 1.6)).toEqual({ width: 400, height: 250 })
    expect(fitSize(stage, 0.5)).toEqual({ width: 300, height: 600 })
    expect(fitSize({ width: 0, height: 0 }, 1.6)).toEqual({ width: 0, height: 0 })
  })

  test('a side smaller than the stage sits in the middle', () => {
    expect(clampView({ zoom: 1, x: -90, y: 40 }, stage, { width: 400, height: 250 })).toEqual({ zoom: 1, x: 0, y: 175 })
  })

  test('a side bigger than the stage cannot be pushed off it', () => {
    expect(clampView({ zoom: 3, x: 500, y: -900 }, stage, { width: 400, height: 250 })).toEqual({ zoom: 3, x: 0, y: -150 })
  })

  test('the zoom is held between one and the most', () => {
    expect(clampView({ zoom: 20, x: 0, y: 0 }, stage, { width: 400, height: 250 }).zoom).toBe(5)
    expect(clampView({ zoom: 0.2, x: 0, y: 0 }, stage, { width: 400, height: 250 }).zoom).toBe(1)
  })

  test('filling a wide screen on a tall phone zooms to its height', () => {
    expect(fillZoom(stage, { width: 400, height: 250 })).toBe(2.4)
  })

  test('a view on a spot puts it in the middle', () => {
    const picture = { width: 400, height: 250 }
    const view = viewOn({ x: 0.5, y: 0.5 }, 3, stage, picture)
    expect(view.x + 0.5 * picture.width * view.zoom).toBe(200)
    expect(view.y + 0.5 * picture.height * view.zoom).toBe(300)
    // A corner cannot be centred: it stops at the edge.
    expect(viewOn({ x: 0, y: 0 }, 3, stage, picture)).toEqual({ zoom: 3, x: 0, y: 0 })
  })
})
