import { describe, expect, test } from 'bun:test'
import { THUMBNAIL_MAX_BYTES, deliverablesFirst, fileTypeLabel, showsThumbnail, sizeLabel, toReplyFiles } from './replyFiles'

describe('toReplyFiles', () => {
  test('keeps well-formed entries and drops the rest', () => {
    const files = toReplyFiles([
      { path: 'Exports/2026-11/a.xlsx', name: 'a.xlsx', mime: 'x', kind: 'sheet', size: 2048, note: 'Notebooks/Office/a.md', fidelity: 'Kept.' },
      { path: 5, name: 'bad' },
      'text',
      { path: 'b.bin', name: 'b.bin', kind: 'weird' },
    ])
    expect(files?.map((f) => f.path)).toEqual(['Exports/2026-11/a.xlsx', 'b.bin'])
    expect(files?.[0].note).toBe('Notebooks/Office/a.md')
    expect(files?.[1].kind).toBe('file')
  })
  test('nothing usable is undefined', () => {
    expect(toReplyFiles(undefined)).toBeUndefined()
    expect(toReplyFiles([])).toBeUndefined()
  })
  test('sizes read in plain units', () => {
    expect([sizeLabel(10), sizeLabel(2048), sizeLabel(3 * 1024 * 1024)]).toEqual(['10 B', '2 KB', '3.0 MB'])
  })
})

test('deliverable files come before notes, each group in order', () => {
  const f = (name: string) => ({ name, path: `Files/${name}` })
  expect(deliverablesFirst([f('Research.md'), f('Plan.html'), f('Notes.txt'), f('Prices.xlsx')]).map((x) => x.name)).toEqual(['Plan.html', 'Prices.xlsx', 'Research.md', 'Notes.txt'])
  expect(fileTypeLabel(f('Prices.xlsx'))).toBe('XLSX')
  expect(fileTypeLabel(f('README'))).toBe('')
})

test('a small picture shows in its card and a photo, a pdf or an odd type does not', () => {
  const f = (kind: string, mime: string, size: number) => ({ kind, mime, size }) as Parameters<typeof showsThumbnail>[0]
  expect(showsThumbnail(f('image', 'image/png', 90_000))).toBe(true)
  expect(showsThumbnail(f('image', 'image/jpeg', THUMBNAIL_MAX_BYTES))).toBe(true)
  expect(showsThumbnail(f('image', 'image/png', THUMBNAIL_MAX_BYTES + 1))).toBe(false)
  expect(showsThumbnail(f('image', 'image/png', 0))).toBe(false)
  expect(showsThumbnail(f('image', 'image/svg+xml', 1_000))).toBe(false)
  expect(showsThumbnail(f('pdf', 'application/pdf', 1_000))).toBe(false)
})
