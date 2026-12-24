import { afterEach, describe, expect, test } from 'bun:test'
import { HqHttpError } from './hqAuth'
import { connectionState, type ConnectionInputs } from './connection'
import { SECRETS_IDLE_POLL_MS, SECRETS_WAITING_POLL_MS, secretsPollMs } from './usePendingSecrets'
import { useHQStore } from '~/store/hqStore'
import { useThreadStore } from '~/store/threadStore'

const before = useHQStore.getState()
afterEach(() => useHQStore.setState({ wsConnected: before.wsConnected, connectedOnce: before.connectedOnce }))

const inputs: ConnectionInputs = {
  status401: false,
  online: true,
  helloAnsweredAt: null,
  lastHelloMs: null,
  hello: null,
  socketOpen: false,
  aiDown: false,
  proxyUpstreamGone: false,
  lite: false,
  inHub: false,
}

describe('a page that is opening', () => {
  test('says Connecting before its first connection and Reconnecting after one was lost', () => {
    expect(connectionState({ ...inputs, connectedOnce: false }, 0).words).toBe('Connecting')
    expect(connectionState({ ...inputs, connectedOnce: true }, 0).words).toBe('Reconnecting')
  })

  test('remembers that the socket was open once', () => {
    useHQStore.setState({ wsConnected: false, connectedOnce: false })
    useHQStore.getState().setWsConnected(true)
    useHQStore.getState().setWsConnected(false)
    expect(useHQStore.getState().connectedOnce).toBe(true)
  })

  test('the chat list counts as answered only once HQ sent it, even an empty one', () => {
    useThreadStore.setState({ listed: false })
    useThreadStore.getState().setThreads([])
    expect(useThreadStore.getState().listed).toBe(true)
  })
})

describe('secrets a helper waits for', () => {
  test('a refused list is not asked for again on a timer', () => {
    expect(secretsPollMs(0, new HqHttpError('no web token', 403))).toBe(false)
    expect(secretsPollMs(0, new HqHttpError('sign in', 401))).toBe(false)
  })
  test('other failures and quiet lists stay on the slow timer, a waiting one on the faster', () => {
    expect(secretsPollMs(0, new HqHttpError('busy', 503))).toBe(SECRETS_IDLE_POLL_MS)
    expect(secretsPollMs(0, null)).toBe(SECRETS_IDLE_POLL_MS)
    expect(secretsPollMs(2, null)).toBe(SECRETS_WAITING_POLL_MS)
  })
})
