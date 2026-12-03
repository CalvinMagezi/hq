import { afterEach, describe, expect, test } from 'bun:test'
import { CLOSED_PANE, folderLabel, paneShowsRequests, readAutoOpened, shouldAutoOpen, writeAutoOpened } from './workPane'
import { useWorkPane } from '~/store/workPaneStore'

afterEach(() => useWorkPane.setState({ byThread: {} }))

describe('when the work pane opens by itself', () => {
  test('once per chat, with a request waiting and room for the pane', () => {
    expect(shouldAutoOpen({ waiting: 2, docked: true, already: false })).toBe(true)
    expect(shouldAutoOpen({ waiting: 2, docked: true, already: true })).toBe(false)
    expect(shouldAutoOpen({ waiting: 2, docked: false, already: false })).toBe(false)
    expect(shouldAutoOpen({ waiting: 0, docked: true, already: false })).toBe(false)
  })
  test('storage that cannot be read means a chat that has not opened yet', () => {
    expect(readAutoOpened()).toEqual([])
    expect(() => writeAutoOpened(['a'])).not.toThrow()
  })
  test('says where a note was saved', () => {
    expect(folderLabel('Notebooks/Daily/Plan.md')).toBe('Vault › Daily')
    expect(folderLabel('Notebooks/Plan.md')).toBe('Vault')
  })
})

describe('the pane of each chat', () => {
  test('a chat nobody opened is closed on Needs you, and closing one leaves the others alone', () => {
    const pane = useWorkPane.getState()
    expect(pane.get('a')).toEqual(CLOSED_PANE)
    expect(CLOSED_PANE.tab).toBe('needs')
    pane.showTab('a', 'activity')
    pane.showTab('b', 'helpers')
    expect(useWorkPane.getState().get('a')).toMatchObject({ open: true, tab: 'activity' })
    expect(useWorkPane.getState().get('b')).toMatchObject({ open: true, tab: 'helpers' })
    useWorkPane.getState().close('a')
    expect(useWorkPane.getState().get('a').open).toBe(false)
    expect(useWorkPane.getState().get('b').open).toBe(true)
  })
  test('toggle flips it and the tab stays for next time', () => {
    const pane = useWorkPane.getState()
    pane.showTab('a', 'tasks')
    pane.toggle('a')
    expect(useWorkPane.getState().get('a').open).toBe(false)
    pane.toggle('a')
    expect(useWorkPane.getState().get('a')).toMatchObject({ open: true, tab: 'tasks' })
  })
})

describe('one request, one live answer', () => {
  test('the thread keeps stubs only while the pane shows Needs you', () => {
    expect(paneShowsRequests({ open: true, tab: 'needs' })).toBe(true)
    expect(paneShowsRequests({ open: true, tab: 'activity' })).toBe(false)
    expect(paneShowsRequests({ open: false, tab: 'needs' })).toBe(false)
  })
})
