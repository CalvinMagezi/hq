import { beforeEach, describe, expect, test } from 'bun:test'
import { HqHttpError, readJson } from './hqAuth'
import { useToasts } from './toast'
import { STALE_SHELL_MESSAGE, shellBuild } from './swCache'
import {
  CLIENT_LEVEL,
  failureLine,
  keepUnsaved,
  listenForMenuReload,
  listenForStaleShell,
  MENU_RELOAD_EVENT,
  noteHelloVersion,
  onBeforeReload,
  pageIsOlder,
  reloadForNewer,
  resetVersionForTests,
  takeUnsaved,
} from './version'

const NEWER_TEXT = 'A newer HQ is running. Reload to keep going.'

beforeEach(() => {
  resetVersionForTests()
  useToasts.setState({ toasts: [] })
})

describe('a newer HQ than the open page', () => {
  test('min_client above the page level is older, equal or missing is not', () => {
    expect(pageIsOlder(CLIENT_LEVEL + 1)).toBe(true)
    expect(pageIsOlder(CLIENT_LEVEL)).toBe(false)
    expect(pageIsOlder(undefined)).toBe(false)
    expect(pageIsOlder('2')).toBe(false)
  })

  test('check 1: a hello with a newer min_client shows the V1 toast with Reload, once', () => {
    noteHelloVersion({ min_client: CLIENT_LEVEL + 1 })
    noteHelloVersion({ min_client: CLIENT_LEVEL + 1 })
    const toasts = useToasts.getState().toasts
    expect(toasts.map((x) => x.text)).toEqual([NEWER_TEXT])
    expect(toasts[0].action?.label).toBe('Reload')
  })

  test('a hello that is not newer shows nothing', () => {
    noteHelloVersion({ min_client: CLIENT_LEVEL })
    expect(useToasts.getState().toasts).toEqual([])
  })

  test('V4: a 426 from HQ shows the toast and the failure line names the action', async () => {
    const res = new Response(JSON.stringify({ error: 'upgrade', min_client: 9 }), { status: 426 })
    const err = await readJson(res).catch((e: unknown) => e)
    expect(err).toBeInstanceOf(HqHttpError)
    expect(useToasts.getState().toasts.map((x) => x.text)).toEqual([NEWER_TEXT])
    expect(failureLine(err, 'fail_archive_chat_newer', 'other')).toBe("Couldn't archive this chat. A newer HQ is running. Reload to keep going.")
    expect(failureLine(new HqHttpError('x', 500), 'fail_archive_chat_newer', 'other')).toBe('other')
  })
})

describe('Reload keeps drafts', () => {
  test('check 2: every draft is written down before the page reloads', async () => {
    const order: string[] = []
    onBeforeReload(() => order.push('composer'))
    onBeforeReload(() => order.push('note'))
    onBeforeReload(() => {
      throw new Error('storage blocked')
    })
    await reloadForNewer(() => order.push('reload'))
    expect(order).toEqual(['composer', 'note', 'reload'])
  })

  test('unsaved text survives one reload and is handed back once', () => {
    const store = new Map<string, string>()
    ;(globalThis as { sessionStorage?: unknown }).sessionStorage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    }
    keepUnsaved('note:a.md', 'half typed')
    expect(takeUnsaved('note:a.md')).toBe('half typed')
    expect(takeUnsaved('note:a.md')).toBeNull()
  })
})

describe('an old build kept by a slow load', () => {
  test('the worker saying the shell was stale shows the Reload toast, once', () => {
    const target = new EventTarget()
    const stop = listenForStaleShell(target)
    target.dispatchEvent(Object.assign(new Event('message'), { data: { type: STALE_SHELL_MESSAGE } }))
    target.dispatchEvent(Object.assign(new Event('message'), { data: { type: STALE_SHELL_MESSAGE } }))
    target.dispatchEvent(Object.assign(new Event('message'), { data: { type: 'something-else' } }))
    stop()
    expect(useToasts.getState().toasts.map((x) => x.text)).toEqual([NEWER_TEXT])
  })

  test('two shells of one build match whatever else differs, another build does not', () => {
    const a = '<script src="/assets/index-AAA.js"></script><link href="/assets/index-BBB.css">'
    const sameBuild = '<!-- served 2 --><link href="/assets/index-BBB.css"><script src="/assets/index-AAA.js"></script>'
    const newer = '<script src="/assets/index-CCC.js"></script><link href="/assets/index-BBB.css">'
    expect(shellBuild(a)).toBe(shellBuild(sameBuild))
    expect(shellBuild(a)).not.toBe(shellBuild(newer))
  })
})

describe("the desktop app's Reload", () => {
  test('the page takes hq:reload over and reloads after writing drafts down', async () => {
    const target = new EventTarget()
    const order: string[] = []
    onBeforeReload(() => order.push('draft'))
    const stop = listenForMenuReload(target, () => order.push('reload'))
    const event = new Event(MENU_RELOAD_EVENT, { cancelable: true })
    expect(target.dispatchEvent(event)).toBe(false)
    await new Promise((r) => setTimeout(r, 0))
    stop()
    expect(order).toEqual(['draft', 'reload'])
    expect(target.dispatchEvent(new Event(MENU_RELOAD_EVENT, { cancelable: true }))).toBe(true)
  })
})
