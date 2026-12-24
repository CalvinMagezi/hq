import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AppLockSection } from '~/components/settings/AppLockSection'
import { TrustedSites } from '~/components/settings/TrustedSites'
import { HelpersAsk } from '~/components/settings/HelpersAsk'
import { useState } from 'react'
import { fetchSettings, type HqSettings } from '~/lib/settingsApi'
import { t, type StringKey } from '~/strings'
import { useHqAnswers } from '~/lib/connection'
import { BackupView, FoldersView, SafetyView, type SafetyTab } from '~/components/settings/SettingsViews'
import { BACKUP_STATUS_KEY, fetchBackupStatus } from '~/lib/backupStatus'
import { Dialog } from '~/components/ui/Dialog'
import { SettingsSkeleton } from '~/components/settings/SettingsSkeleton'
import { fetchHello } from '~/lib/hello'
import { HqHttpError } from '~/lib/hqAuth'
import { ChatAppsSection } from '~/components/settings/ChatAppsSection'
import { UsagePage } from '~/components/settings/UsageLimits'
import { DevicesSection } from '~/components/settings/DevicesSection'
import { GithubConnect } from '~/components/sessions/GithubConnect'
import { ProviderKeysSection } from '~/components/settings/ProviderKeysSection'
import { CopilotConnect } from '~/components/settings/CopilotConnect'
import { ModelPicker } from '~/components/settings/ModelPicker'
import { SESSION_FOLDERS_QUERY_KEY, listSessionFolders, revokeSessionFolder, type FolderGrant } from '~/lib/sessionFoldersApi'
import { AccessView } from '~/components/settings/AccessView'
import { LockboxSection } from './LockboxSection'
import { MemorySection } from '~/components/settings/MemorySection'
import { RelatedPages } from '~/components/settings/RelatedPages'
import { SANDBOX_GRANTS_QUERY_KEY, SANDBOX_PROFILES_QUERY_KEY, SANDBOX_RULES_QUERY_KEY, SANDBOX_SUMMARY_QUERY_KEY, getSandboxSummary, listSandboxGrants, listSandboxProfiles, listSandboxRules, revokeSandboxGrant } from '~/lib/sandboxGrantsApi'

function useSettingsData() {
  return useQuery({ queryKey: ['settings'], queryFn: fetchSettings })
}

const HTTP_NOT_FOUND = 404

/** An older server has no folder routes; the section then stays hidden. */
function isMissingRoute(err: unknown): boolean {
  return err instanceof HqHttpError && err.status === HTTP_NOT_FOUND
}

/** The last part of a folder path, the way the dialog names it. */
function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path
}

function LoadFailed({ words = 'settings_failed_safety', onRetry }: { words?: StringKey; onRetry?: () => void }) {
  return (
    <div className="a-card" role="status">
      <b>{t(words)}</b>
      <span className="a-muted">{t('settings_failed_body')}</span>
      {onRetry && (
        <button type="button" className="a-btn secondary" onClick={onRetry}>
          {t('settings_try_again')}
        </button>
      )}
    </div>
  )
}

export function SessionFoldersSection() {
  const client = useQueryClient()
  const reachable = useHqAnswers()
  const { data, error } = useQuery({
    queryKey: SESSION_FOLDERS_QUERY_KEY,
    queryFn: listSessionFolders,
    retry: (failureCount, err) => !isMissingRoute(err) && failureCount < 1,
  })
  const act = useMutation({
    mutationFn: (id: number) => revokeSessionFolder(id),
    onSettled: () => client.invalidateQueries({ queryKey: SESSION_FOLDERS_QUERY_KEY }),
  })
  const [asking, setAsking] = useState<FolderGrant | null>(null)

  if (isMissingRoute(error)) return null
  if (!data) {
    return error ? <LoadFailed onRetry={() => client.invalidateQueries({ queryKey: SESSION_FOLDERS_QUERY_KEY })} /> : <SettingsSkeleton label={t('settings_loading')} />
  }

  return (
    <>
      <FoldersView grants={data.grants} canChange={reachable} busy={act.isPending} onRevoke={setAsking} />
      {asking && (
        <Dialog
          kind="red"
          title={t('revoke_folder_title', { folder: folderName(asking.path) })}
          body={t('revoke_folder_body', { host: asking.host, path: asking.path })}
          keepLabel={t('revoke_folder_keep')}
          actLabel={t('revoke_folder_act')}
          busyLabel={t('confirm_busy_revoking')}
          busy={act.isPending}
          onKeep={() => setAsking(null)}
          onAct={() => {
            act.mutate(asking.id, { onSettled: () => setAsking(null) })
          }}
        />
      )}
    </>
  )
}

function WhichAi({ s }: { s: HqSettings }) {
  const { backends, model } = s
  return (
    <section className="flex flex-col gap-2">
      <h3 className="a-grp">{t('settings_which_ai')}</h3>
      <CopilotConnect />
      <ModelPicker />
      <div className="a-set">
        <div className="a-li">
          <div className="a-li-main">
            <b>{t('settings_ai_model')}</b>
            <span>{model.active}</span>
            {model.local_only && <span>{t('settings_ai_local_only')}</span>}
          </div>
        </div>
      </div>
      {backends.configured && (
        <>
          <h3 className="a-grp">{t('settings_which_answers')}</h3>
          <div className="a-set">
            {backends.entries.map((b) => (
              <div key={b.name} className="a-li">
                <div className="a-li-main">
                  <b>{b.name}</b>
                  <span>
                    {[b.model, b.effort ? t('settings_chain_effort', { effort: b.effort }) : null, b.endpoint_host ? t('settings_chain_at', { host: b.endpoint_host }) : null]
                      .filter(Boolean)
                      .join(' · ')}
                  </span>
                  {!b.primary && <span>{t('settings_chain_next')}</span>}
                </div>
                {b.primary && <span className="a-kind sm">{t('settings_chain_first')}</span>}
              </div>
            ))}
          </div>
        </>
      )}
    </section>
  )
}

export function KeysPage() {
  const { data, isError, refetch } = useSettingsData()
  if (!data) return isError ? <LoadFailed words="settings_failed_safety" onRetry={() => void refetch()} /> : <SettingsSkeleton label={t('settings_loading')} />
  return (
    <div className="flex flex-col gap-4">
      <ProviderKeysSection rows={data.provider_keys} />
      <WhichAi s={data} />
      <RelatedPages page="keys" />
    </div>
  )
}

export function MessagingPage() {
  return <ChatAppsSection />
}

export function DevicesPage() {
  return (
    <div className="flex flex-col gap-4">
      <DevicesSection />
      <RelatedPages page="devices" />
    </div>
  )
}

export function SpendingPage() {
  return <UsagePage />
}

export function SafetyPage() {
  const { data: s, isError, refetch } = useSettingsData()
  const [tab, setTab] = useState<SafetyTab>('safety')
  if (!s) return isError ? <LoadFailed onRetry={() => void refetch()} /> : <SettingsSkeleton label={t('settings_loading')} />
  return (
    <>
      <SafetyView s={s} tab={tab} onTab={setTab} />
      {tab === 'safety' && <AppLockSection />}
      {tab === 'safety' && <HelpersAsk />}
      {tab === 'safety' && <RelatedPages page="safety" />}
    </>
  )
}

export function GithubPage() {
  return <GithubConnect />
}

export function FoldersPage() {
  return <SessionFoldersSection />
}

const retryUnlessMissing = (failureCount: number, err: unknown) => !isMissingRoute(err) && failureCount === 0

export function AccessSection() {
  const client = useQueryClient()
  const reachable = useHqAnswers()
  const grants = useQuery({
    queryKey: SANDBOX_GRANTS_QUERY_KEY,
    queryFn: () => listSandboxGrants(),
    retry: retryUnlessMissing,
  })
  const profiles = useQuery({
    queryKey: SANDBOX_PROFILES_QUERY_KEY,
    queryFn: listSandboxProfiles,
    retry: retryUnlessMissing,
  })
  const rules = useQuery({
    queryKey: SANDBOX_RULES_QUERY_KEY,
    queryFn: listSandboxRules,
    retry: retryUnlessMissing,
  })
  const summary = useQuery({
    queryKey: SANDBOX_SUMMARY_QUERY_KEY,
    queryFn: () => getSandboxSummary(7),
    retry: retryUnlessMissing,
  })
  const [revokeError, setRevokeError] = useState<string | null>(null)
  const act = useMutation({
    mutationFn: (id: string) => revokeSandboxGrant(id),
    onMutate: () => setRevokeError(null),
    onError: (e) => setRevokeError(e instanceof Error ? e.message : t('grants_revoke_failed')),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: SANDBOX_GRANTS_QUERY_KEY })
      void client.invalidateQueries({ queryKey: SANDBOX_RULES_QUERY_KEY })
      void client.invalidateQueries({ queryKey: SANDBOX_SUMMARY_QUERY_KEY })
    },
  })

  if (isMissingRoute(grants.error) && isMissingRoute(profiles.error)) return null
  if (!grants.data || !profiles.data) {
    return grants.error || profiles.error ? (
      <LoadFailed
        onRetry={() => {
          void client.invalidateQueries({ queryKey: SANDBOX_GRANTS_QUERY_KEY })
          void client.invalidateQueries({ queryKey: SANDBOX_PROFILES_QUERY_KEY })
          void client.invalidateQueries({ queryKey: SANDBOX_RULES_QUERY_KEY })
          void client.invalidateQueries({ queryKey: SANDBOX_SUMMARY_QUERY_KEY })
        }}
      />
    ) : (
      <SettingsSkeleton label={t('settings_loading')} />
    )
  }

  return (
    <AccessView
      grants={grants.data.grants}
      profiles={profiles.data.profiles}
      rules={rules.data?.rules ?? []}
      summary={summary.data ?? null}
      canChange={reachable}
      revokingId={act.isPending ? (act.variables ?? null) : null}
      error={revokeError}
      onRevoke={(id) => act.mutate(id)}
      sites={<TrustedSites />}
    />
  )
}

export function AccessPage() {
  return <AccessSection />
}

export function LockboxPage() {
  return <LockboxSection />
}

export function MemoryPage() {
  return <MemorySection />
}

export function BackupPage() {
  const backup = useQuery({ queryKey: BACKUP_STATUS_KEY, queryFn: fetchBackupStatus })
  const hello = useQuery({ queryKey: ['hello'], queryFn: ({ signal }) => fetchHello(signal) }).data
  if (backup.isError && !backup.data) {
    return <LoadFailed words="settings_backup_load_failed" onRetry={() => void backup.refetch()} />
  }
  if (backup.data === undefined) {
    return <SettingsSkeleton label={t('settings_loading')} />
  }
  return <BackupView status={backup.data} canStart={false} version={hello?.version ?? null} />
}
