import { describe, expect, test } from 'bun:test'
import { HqHttpError } from './hqAuth'
import { plotIsThis, servedFrom, shapeUrl, tileIsThis } from './dashServer'

describe('asking HQ for a dashboard block', () => {
  test('the request names the note and the block, and carries the dropdown choices as a JSON list', () => {
    const url = shapeUrl({ path: 'Notebooks/Stock take.md', kind: 'tile', index: 2, filters: [{ column: 'Region', value: 'North' }] })
    const [route, query] = url.split('?')
    expect(route).toBe('/api/suite/tile')
    const q = new URLSearchParams(query)
    expect(q.get('path')).toBe('Notebooks/Stock take.md')
    expect(q.get('index')).toBe('2')
    expect(JSON.parse(q.get('filters') ?? '')).toEqual([['Region', 'North']])
  })

  test('with no dropdown chosen the request has no filters at all', () => {
    const url = shapeUrl({ path: 'a.md', kind: 'plot', index: 0, filters: [] })
    expect(url).toBe('/api/suite/plot?path=a.md&index=0')
  })

  test('HQ refusing a block with a sentence is shown; HQ not being reached is not an answer', () => {
    expect(servedFrom(new HqHttpError('the range has no numbers', 422))).toEqual({ state: 'refused', message: 'the range has no numbers' })
    expect(servedFrom(new HqHttpError('not found', 404)).state).toBe('offline')
    expect(servedFrom(new HqHttpError('bad gateway', 502)).state).toBe('offline')
    expect(servedFrom(new TypeError('Failed to fetch')).state).toBe('offline')
  })

  test('an answer about another block is not taken for this one', () => {
    expect(tileIsThis({ label: 'Gross', text: 'UGX 1', cells: 1 }, { label: 'Gross' })).toBe(true)
    expect(tileIsThis({ label: 'sum', text: '1', cells: 1 }, { fn: 'sum' })).toBe(true)
    expect(tileIsThis({ label: 'sum', text: '1', cells: 1 }, {})).toBe(true)
    expect(tileIsThis({ label: 'Net', text: '1', cells: 1 }, { label: 'Gross' })).toBe(false)
    expect(plotIsThis({ type: 'bar', title: 'Sales', labels: [], series: [] }, { type: 'bar', title: 'Sales' })).toBe(true)
    expect(plotIsThis({ type: 'bar', labels: [], series: [] }, { type: 'bar' })).toBe(true)
    expect(plotIsThis({ type: 'line', labels: [], series: [] }, { type: 'bar' })).toBe(false)
    expect(plotIsThis({ type: 'bar', title: 'Other', labels: [], series: [] }, { type: 'bar' })).toBe(false)
  })
})
