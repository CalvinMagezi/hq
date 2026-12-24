import { useCallback, useEffect, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { ErrorText } from '~/components/sessions/ErrorText'
import { GITHUB_QUERY_KEY, githubApi, type GithubLink, type GithubRepo, type GithubRun } from '~/lib/github'
import { t } from '~/strings'
import { FoldCard } from '~/components/ui/FoldCard'

const open = (url: string | null | undefined) => {
  if (url) window.open(url, '_blank', 'noopener')
}

function Repo({ repo, onAllow }: { repo: GithubRepo; onAllow: () => void }) {
  const { report } = repo
  return (
    <li className="a-card">
      <b className="a-body-b">{report.repo}</b>
      <p className="a-body-sm">{t(report.has_ci ? 'github_has_ci' : 'github_no_ci')}</p>
      <p className="a-body-sm">{t(report.protected ? 'github_protected' : 'github_unprotected')}</p>
      {report.secrets.length > 0 && <p className="a-body-sm a-warn-t">{t('github_uses_secrets', { names: report.secrets.join(', ') })}</p>}
      {report.previews.length > 0 && <p className="a-body-sm a-warn-t">{t('github_uses_previews', { names: report.previews.join(', ') })}</p>}
      {repo.flagged && !repo.picked && (
        <>
          <p className="a-body-sm">{t('github_flag_why')}</p>
          <button type="button" className="a-btn secondary compact" onClick={onAllow}>
            {t('github_allow_repo')}
          </button>
        </>
      )}
    </li>
  )
}

/** What a folded card says about the connection. */
function standingNote(link: GithubLink | null): string | undefined {
  if (link?.standing === 'connected') return link.owner ?? undefined
  return link?.standing === 'not_connected' ? t('trail_github_off') : undefined
}

/**
 * GitHub connection on the web, in the same words and steps as the phone's sheet. `folded` is for a page about
 * something else: one line, unless the connection has a step left to finish.
 */
export function GithubConnect({ folded = false }: { folded?: boolean }) {
  const [link, setLink] = useState<GithubLink | null>(null)
  const [failed, setFailed] = useState(false)
  const client = useQueryClient()

  const run = useCallback<GithubRun>(async (work) => {
    try {
      await work?.()
      const now = await githubApi.status()
      setLink(now)
      client.setQueryData(GITHUB_QUERY_KEY, now)
      setFailed(false)
    } catch {
      setFailed(true)
    }
  }, [client])

  useEffect(() => {
    void run()
  }, [run])

  const connect = () => run(async () => open((await githubApi.connect()).url))
  const disconnect = () => run(async () => open((await githubApi.disconnect()).settings_url))

  const unfinished = failed || link?.standing === 'needs_install' || link?.standing === 'reconnect'
  return (
    <FoldCard title={t('github_title')} note={standingNote(link)} open={!folded || unfinished}>
      <p className="a-body-sm">{t('github_what_it_does')}</p>
      {failed && <ErrorText>{t('github_failed')}</ErrorText>}
      {!link && !failed && <p className="a-body-sm">{t('github_looking')}</p>}
      {link?.standing === 'not_connected' && (
        <>
          <p className="a-body-sm">{t('github_connect_body')}</p>
          <p className="a-body-sm a-warn-t">{t('github_choose_select')}</p>
          <p className="a-body-sm">{t('github_web_same_device')}</p>
          <button type="button" className="a-btn secondary compact" onClick={connect}>
            {t('github_connect')}
          </button>
        </>
      )}
      {link?.standing === 'needs_install' && (
        <>
          <p className="a-body-sm">{t('github_install_body')}</p>
          <p className="a-body-sm a-warn-t">{t('github_choose_select')}</p>
          <button type="button" className="a-btn secondary compact" onClick={() => open(link.install_url)}>
            {t('github_install')}
          </button>
        </>
      )}
      {link?.standing === 'reconnect' && (
        <>
          <p className="a-body-sm a-warn-t">{t('github_reconnect_body')}</p>
          <button type="button" className="a-btn secondary compact" onClick={connect}>
            {t('github_reconnect')}
          </button>
        </>
      )}
      {link?.standing === 'connected' && (
        <>
          <b className="a-body-b">{t('github_connected_as', { owner: link.owner ?? '' })}</b>
          {link.repository_selection === 'all' && <p className="a-body-sm a-warn-t">{t('github_all_repos')}</p>}
          {link.repos.length === 0 && <p className="a-body-sm">{t('github_no_repos')}</p>}
          <ul>
            {link.repos.map((repo) => (
              <Repo key={repo.report.repo} repo={repo} onAllow={() => run(async () => void (await githubApi.confirm(repo.report.repo)))} />
            ))}
          </ul>
        </>
      )}
      {link && link.standing !== 'not_connected' && (
        <button type="button" className="a-btn secondary compact" onClick={disconnect}>
          {t('github_disconnect')}
        </button>
      )}
    </FoldCard>
  )
}
