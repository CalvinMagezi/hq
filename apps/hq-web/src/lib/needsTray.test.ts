import { describe, expect, test } from 'bun:test'
import fixtures from '../../../../crates/hq-web/tests/fixtures/waiting_items.json'
import type { NotificationItem } from './notificationsApi'
import { stripCanDraw, trayHiddenOn, trayItems, trayLine } from './needsTray'

const items = fixtures as unknown as Record<string, NotificationItem>
const at = (name: string, created_at: string): NotificationItem => ({ ...items[name], created_at })

describe('the Needs you tray', () => {
  test('what holds work up leads, oldest first, and the rest follows', () => {
    const listed = trayItems([
      at('task_review', '2026-01-01T00:00:00Z'),
      at('approval', '2026-01-03T00:00:00Z'),
      at('desk_cap', '2026-01-02T00:00:00Z'),
      { ...items.approval, id: 'val_done', state: 'resolved' },
      { ...items.approval, id: 'val_update', waiting: undefined },
      { ...items.approval, id: 'val_quiet', silenced: true },
    ])
    expect(listed.map((i) => i.waiting.kind)).toEqual(['desk_cap', 'approval', 'task_review'])
    expect(listed.map((i) => i.waiting.blocks)).toEqual([true, true, false])
  })

  test('a request raised in the topic on screen is left to that topic', () => {
    const asked = { ...items.approval, chat_topic: { id: 'tp', tag: 'shop', name: 'Shop' } }
    expect(trayItems([asked], '/topics/tp')).toHaveLength(0)
    expect(trayItems([asked], '/topics/other')).toHaveLength(1)
    expect(trayItems([asked], '/topics')).toHaveLength(1)
    expect(trayLine(asked)).toStartWith('#shop · ')
  })

  test('the pages that already show the cards have no tray', () => {
    for (const path of ['/chat', '/inbox/val_1', '/bar', '/signin']) expect(trayHiddenOn(path)).toBe(true)
    for (const path of ['/', '/tasks', '/helpers/abc', '/settings', '/notes']) expect(trayHiddenOn(path)).toBe(false)
  })

  test('the strip draws plain answers and leaves the rest to the card', () => {
    expect(stripCanDraw(items.approval.waiting!)).toBe(true)
    expect(stripCanDraw(items.desk_cap.waiting!)).toBe(true)
    expect(stripCanDraw(items.sign_in.waiting!)).toBe(false)
  })

  test('the line quotes a message with who it goes to', () => {
    const send = Object.values(items).find((i) => i.waiting?.quote)!
    expect(trayLine(send)).toContain(send.waiting!.quote!.lines[0])
  })

  test('a helper at a prompt shows what it asks to do, never its session id', () => {
    const description = 'Session hs-1 on laptop is blocked on a prompt or approval:\n----- session output -----\nProceed?'
    const dialog = { session_id: 'hs-1', seq: 1, kind: 'command', question: 'Run this command?', command: 'git push\n  origin main', options: [], approve: null, answered: false }
    const helper = { ...items.approval, waiting: undefined, reach: undefined, description }
    expect(trayLine({ ...helper, metadata: { ...helper.metadata, dialog } })).toBe('git push origin main')
    expect(trayLine({ ...helper, metadata: { ...helper.metadata, dialog: { ...dialog, command: null } } })).toBe('Run this command?')
    expect(trayLine({ ...helper, metadata: { ...helper.metadata, dialog: undefined } })).toBe('It stopped to ask before going on.')
  })
})
