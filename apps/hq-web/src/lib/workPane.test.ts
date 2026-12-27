import { afterEach, describe, expect, test } from 'bun:test'
import { CLOSED_PANE, folderLabel } from './workPane'
import { useWorkPane } from '~/store/workPaneStore'

afterEach(() => useWorkPane.setState({ byThread: {} }))

test('says where a note was saved', () => {
  expect(folderLabel('Notebooks/Daily/Plan.md')).toBe('Vault › Daily')
  expect(folderLabel('Notebooks/Plan.md')).toBe('Vault')
})

describe('the pane of each chat', () => {
  test('a chat nobody opened is closed on Tasks, and closing one leaves the others alone', () => {
    const pane = useWorkPane.getState()
    expect(pane.get('a')).toEqual(CLOSED_PANE)
    expect(CLOSED_PANE.tab).toBe('tasks')
    pane.showTab('a', 'tasks')
    pane.showTab('b', 'helpers')
    expect(useWorkPane.getState().get('a')).toMatchObject({ open: true, tab: 'tasks' })
    expect(useWorkPane.getState().get('b')).toMatchObject({ open: true, tab: 'helpers' })
    useWorkPane.getState().close('a')
    expect(useWorkPane.getState().get('a').open).toBe(false)
    expect(useWorkPane.getState().get('b').open).toBe(true)
  })
  test('toggle flips it and the tab stays for next time', () => {
    const pane = useWorkPane.getState()
    pane.showTab('a', 'helpers')
    pane.toggle('a')
    expect(useWorkPane.getState().get('a').open).toBe(false)
    pane.toggle('a')
    expect(useWorkPane.getState().get('a')).toMatchObject({ open: true, tab: 'helpers' })
  })
})
