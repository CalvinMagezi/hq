import { useEffect, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { LoadFailed } from '~/components/settings/LoadFailed'
import { SettingsSkeleton } from '~/components/settings/SettingsSkeleton'
import { useHqAnswers } from '~/lib/connection'
import { finishedSince, type UnderWay } from '~/lib/lockboxLevels'
import { LOCKBOX_QUERY_KEY, TOOL_OPEN, lockboxApi, signInGoing, type BrowserChoice, type Begin, type Done, type LockboxChange } from '~/lib/lockboxApi'
import { executeNotificationAction } from '~/lib/notificationsApi'
import { t } from '~/strings'
import type { SignInShown } from './LockboxSignIn'
import { LockboxView, type LockboxSheet, type LockboxTab } from './LockboxView'

/** From here the tool's name and five agents fit side by side. */
const TABLE_FROM_PX = 820
/** How often to look whether a sign-in at a tool is finished. */
const LOOK_AGAIN_MS = 3000

/** Whether what the ref names has room for the table. The page sits beside a list, so the window's own width does not say. */
function useRoom() {
  const at = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState(false)
  useEffect(() => {
    const el = at.current
    if (!el) return
    const seen = new ResizeObserver(([e]) => setRoom((e?.contentRect.width ?? 0) >= TABLE_FROM_PX))
    seen.observe(el)
    return () => seen.disconnect()
  }, [])
  return [at, room] as const
}

/** Settings > Lockbox: loads it and runs each change. Every change answers with the whole of it. */
export function LockboxSection() {
  const client = useQueryClient()
  const reachable = useHqAnswers()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [tab, setTab] = useState<LockboxTab>('tools')
  const [sheet, setSheet] = useState<LockboxSheet | null>(null)
  const [frame, wide] = useRoom()
  // Set while the owner signs in at a tool. The tool's page comes back to HQ in a tab of its
  // own, or on another device, so this page looks for itself until the sign-in is there.
  const [underWay, setUnderWay] = useState<UnderWay | null>(null)
  const box = useQuery({ queryKey: LOCKBOX_QUERY_KEY, queryFn: lockboxApi.show, retry: 1, refetchInterval: underWay ? LOOK_AGAIN_MS : false, refetchOnWindowFocus: underWay ? 'always' : true })
  const finished = underWay && box.data ? finishedSince(underWay, box.data.items) : undefined
  useEffect(() => {
    if (!finished) return
    setUnderWay(null)
    setSheet({ kind: 'item', name: finished, fresh: true })
  }, [finished])
  const [signIn, setSignIn] = useState<SignInShown | null>(null)
  // HQ signs in by itself once the card is answered, here or on the phone: this only watches.
  const watched = signIn?.run && signInGoing(signIn.run) ? signIn.run.id : null
  const progress = useQuery({
    queryKey: ['lockbox-sign-in', watched],
    queryFn: () => lockboxApi.signInStatus(watched ?? ''),
    enabled: watched !== null,
    refetchInterval: 1000,
    retry: false,
  })
  const latest = progress.data && progress.data.id === signIn?.run?.id ? progress.data : signIn?.run
  const shown: SignInShown | null = signIn && {
    ...signIn,
    run: latest ?? null,
    error: signIn.error ?? (watched !== null && progress.error ? progress.error.message : null),
  }

  const failed = (e: unknown) => (e instanceof Error && e.message ? e.message : t('memory_action_failed'))
  const startSignIn = async (name: string, where?: BrowserChoice) => {
    setSignIn({ name, run: null, error: null })
    try {
      const run = await lockboxApi.signIn(name, where)
      setSignIn((now) => (now?.name === name ? { name, run, error: null } : now))
    } catch (e) {
      setSignIn((now) => (now?.name === name ? { name, run: null, error: failed(e) } : now))
    }
  }
  const answerSignIn = async (card: string, yes: boolean) => {
    setBusy(true)
    try {
      await executeNotificationAction(card, yes ? 'approve' : 'dismiss')
    } catch (e) {
      setSignIn((now) => now && { ...now, error: failed(e) })
    } finally {
      setBusy(false)
    }
  }

  const run = async (change: LockboxChange, done?: Done) => {
    setBusy(true)
    setError(null)
    try {
      client.setQueryData(LOCKBOX_QUERY_KEY, await change())
      done?.()
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : t('memory_action_failed'))
    } finally {
      setBusy(false)
    }
  }

  /** Begins a sign-in: the address to open, or null when HQ said no. */
  const begin = async (again: string, at: Begin) => {
    setBusy(true)
    setError(null)
    try {
      const to = await at()
      if (to !== TOOL_OPEN) setUnderWay({ before: box.data?.items ?? [], again })
      return to
    } catch (e) {
      setError(e instanceof Error && e.message ? e.message : t('memory_action_failed'))
      return null
    } finally {
      setBusy(false)
    }
  }
  const show = (next: LockboxSheet | null) => {
    setError(null)
    // The browser may have come back to HQ in its own tab, which this page does not hear about.
    if (next === null && (sheet?.kind === 'google' || sheet?.kind === 'github' || sheet?.kind === 'tool')) void box.refetch()
    setUnderWay(null)
    setSheet(next)
  }
  const close = () => {
    setUnderWay(null)
    setSheet(null)
  }

  const waiting = box.error ? (
    <LoadFailed words="lockbox_load_failed" error={box.error} onRetry={() => void box.refetch()} />
  ) : (
    <SettingsSkeleton label={t('settings_loading')} />
  )
  return (
    <div ref={frame}>
      {box.data ? (
        <LockboxView
          box={box.data}
          tab={tab}
          onTab={setTab}
          wide={wide}
          busy={busy}
          canChange={reachable}
          error={error}
          sheet={sheet}
          onSheet={show}
          onAdd={(key) => void run(() => lockboxApi.put(key), close)}
          onRemove={(name) => void run(() => lockboxApi.remove(name), close)}
          onSwitch={(name, on) => void run(() => lockboxApi.setOn(name, on))}
          onShut={(shut) => void run(() => lockboxApi.setShut(shut))}
          onLevel={(caller, access, item, back, forSecs) => void run(() => lockboxApi.setLevel(caller.who, access, item, forSecs), () => setSheet(back))}
          onDisallow={(p) => void run(() => lockboxApi.disallow(p))}
          onImport={(csv) => void run(() => lockboxApi.importLogins(csv))}
          onBeginGoogle={(s) => begin(s.again, () => lockboxApi.connectGoogle(s))}
          onFinishGoogle={(address) => void run(() => lockboxApi.finishGoogle(address))}
          onBeginGitHub={(again, agents) => begin(again, () => lockboxApi.connectGithub(agents))}
          onBeginTool={(s) => begin(s.again ?? '', () => lockboxApi.connectTool(s))}
          onFinishTool={(address) => void run(() => lockboxApi.finishTool(address))}
          signIn={shown}
          onSignIn={(name, where) => void startSignIn(name, where)}
          onAnswerSignIn={(card, yes) => void answerSignIn(card, yes)}
          onCloseSignIn={() => setSignIn(null)}
        />
      ) : (
        waiting
      )}
    </div>
  )
}
