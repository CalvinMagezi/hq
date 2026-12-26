import { describe, expect, test } from 'bun:test'
import { QueryClient, QueryClientProvider, type QueryKey } from '@tanstack/react-query'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { BACKUP_STATUS_KEY } from '~/lib/backupStatus'
import { CHAT_APPS_QUERY_KEY } from '~/lib/chatAppsApi'
import { HqHttpError } from '~/lib/hqAuth'
import { LOCKBOX_QUERY_KEY } from '~/lib/lockboxApi'
import { MEMORY_QUERY_KEY } from '~/lib/memoryApi'
import { SANDBOX_GRANTS_QUERY_KEY } from '~/lib/sandboxGrantsApi'
import { SESSION_FOLDERS_QUERY_KEY } from '~/lib/sessionFoldersApi'
import { budgetsQuery } from '~/lib/usageApi'
import { t } from '~/strings'
import { AccessPage, BackupPage, FoldersPage, KeysPage, LockboxPage, MemoryPage, MessagingPage, SafetyPage, SpendingPage } from './SettingsPages'

const PAGES: [string, () => ReactNode, QueryKey][] = [
  ['Keys', KeysPage, ['settings']],
  ['Safety', SafetyPage, ['settings']],
  ['Folders', FoldersPage, SESSION_FOLDERS_QUERY_KEY],
  ['Access', AccessPage, SANDBOX_GRANTS_QUERY_KEY],
  ['Backup', BackupPage, BACKUP_STATUS_KEY],
  ['Lockbox', LockboxPage, LOCKBOX_QUERY_KEY],
  ['Memory', MemoryPage, [...MEMORY_QUERY_KEY, 'all', '']],
  ['Messaging', MessagingPage, CHAT_APPS_QUERY_KEY],
  ['Spending', SpendingPage, budgetsQuery.queryKey],
]

async function failedPage(Page: () => ReactNode, queryKey: QueryKey, error: Error): Promise<string> {
  // Without this a static render shows a retry about to start instead of the failure.
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, retryOnMount: false } } })
  await client.prefetchQuery({ queryKey, queryFn: () => Promise.reject(error) })
  const html = renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <Page />
    </QueryClientProvider>,
  )
  return html.replace(/&#x27;/g, "'")
}

describe.each(PAGES)('Settings > %s when the load fails', (_name, Page, queryKey) => {
  test("shows HQ's reason", async () => {
    const html = await failedPage(Page, queryKey, new HqHttpError('Turn on sign-in to use this.', 403))
    expect(html).toContain('Turn on sign-in to use this.')
    expect(html).not.toContain(t('fail_no_answer'))
  })

  test('says HQ did not answer when it did not', async () => {
    const html = await failedPage(Page, queryKey, new TypeError('Failed to fetch'))
    expect(html).toContain(t('fail_no_answer'))
    expect(html).not.toContain('Failed to fetch')
  })
})
