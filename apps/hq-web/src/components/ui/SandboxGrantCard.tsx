import {
  capabilityModeKey,
  starterButtonLabel,
  starterDescription,
  type ParsedSandboxGrant,
  type SandboxGrantProfile,
  type SandboxStarterName,
} from '~/lib/sandboxGrantsApi'
import { profileAllowLines } from '~/components/settings/AccessView'
import { allowKeyHint, handleApprovalKeyDown } from './ApprovalCard'
import { t } from '~/strings'

const REASON_LIMIT = 300

export type SandboxGrantAnswer =
  | { action: 'approve' }
  | { action: 'allow_task' }
  | { action: 'allow_repo' }
  | { action: 'allow_login_repo' }
  | { action: 'allow_starter'; starter: SandboxStarterName }
  | { action: 'dismiss' }

export interface SandboxGrantActionsProps {
  grant: Pick<ParsedSandboxGrant, 'taskId' | 'repo' | 'suggestedStarter'> &
    Partial<Pick<ParsedSandboxGrant, 'capability' | 'resource'>>
  starters?: SandboxGrantProfile[]
  busy?: boolean
  onAnswer: (answer: SandboxGrantAnswer) => void
}

// The same places as `ASKABLE_CREDENTIAL_DIRS` in `hq_core::grants`: folders, and the one file some tools use.
const LOGIN_FOLDERS =
  /(^|\/)(\.(azure|kube|aws|pypirc)|\.config\/(gcloud|gh|gws)|(\.local\/share|Library\/Application Support)\/com\.vercel\.cli|\.cargo\/credentials(\.toml)?|\.terraform\.d\/credentials\.tfrc\.json)\/?$/

function isLoginFolder(resource: string): boolean {
  return LOGIN_FOLDERS.test(resource.trim())
}

/** Ordered owner choices for a sandbox access request: most common safe choice first, with starter contents shown beneath the starter option. */
export function SandboxGrantActions({ grant, starters, busy, onAnswer }: SandboxGrantActionsProps) {
  // A saved login (~/.azure and the like) is revealed to one session at a time: HQ refuses to
  // apply it to a task, a repository or a starter, so those choices are not offered. The one wider
  // choice is to remember that exact login for this repository for 8 hours.
  const loginFolder = grant.capability === 'fs_read' && isLoginFolder(grant.resource ?? '')
  const starterName = !loginFolder && grant.suggestedStarter && grant.repo ? grant.suggestedStarter : null
  const starterProfile = starterName ? starters?.find((s) => s.name === starterName) ?? null : null
  const starterLines = starterProfile ? profileAllowLines(starterProfile) : []

  const allowHint = allowKeyHint()

  return (
    <div className="flex flex-col gap-2" data-testid="grant-actions">
      <button
        type="button"
        className="a-btn secondary self-start"
        disabled={busy}
        aria-busy={busy || undefined}
        onClick={() => onAnswer({ action: 'approve' })}
      >
        {busy ? t('approval_answering') : t('grants_allow_once')}
        {!busy && (
          <kbd className="a-kbd" aria-hidden="true">
            {allowHint}
          </kbd>
        )}
      </button>
      {!loginFolder && grant.taskId && (
        <button
          type="button"
          className="a-btn secondary self-start"
          disabled={busy}
          onClick={() => onAnswer({ action: 'allow_task' })}
        >
          {t('grants_allow_task')}
        </button>
      )}
      {loginFolder && grant.repo && (
        <button
          type="button"
          className="a-btn secondary self-start"
          disabled={busy}
          onClick={() => onAnswer({ action: 'allow_login_repo' })}
        >
          {t('grants_allow_login_repo')}
        </button>
      )}
      {!loginFolder && grant.repo && (
        <button
          type="button"
          className="a-btn secondary self-start"
          disabled={busy}
          onClick={() => onAnswer({ action: 'allow_repo' })}
        >
          {t('grants_allow_repo')}
        </button>
      )}
      {starterName && (
        <div className="flex flex-col gap-1" data-testid="grant-starter-choice">
          <button
            type="button"
            className="a-btn secondary self-start"
            disabled={busy}
            onClick={() => onAnswer({ action: 'allow_starter', starter: starterName })}
          >
            {starterButtonLabel(starterName)}
          </button>
          <div className="flex flex-col gap-0.5 pl-1 a-cap a-muted" data-testid="grant-starter-includes">
            <span>{t('grants_starter_includes', { starter: starterDescription(starterName) })}</span>
            {starterLines.map((line) => (
              <span key={line} className="a-mono break-words">
                {line}
              </span>
            ))}
          </div>
        </div>
      )}
      <button
        type="button"
        className="a-btn safe self-start"
        disabled={busy}
        onClick={() => onAnswer({ action: 'dismiss' })}
      >
        {t('grants_decline')}
        <kbd className="a-kbd" aria-hidden="true">
          {t('approval_kbd_safe')}
        </kbd>
      </button>
    </div>
  )
}

export interface SandboxGrantCardProps {
  grant: ParsedSandboxGrant
  starters?: SandboxGrantProfile[]
  busy?: boolean
  error?: string | null
  onAnswer: (answer: SandboxGrantAnswer) => void
  /** False when the card sits inside an article that already renders the title header. */
  showTitle?: boolean
}

/** Owner decision card for a sandbox-grants request: exact resource and mode, task, repo, expiry, helper's words, and standing-access choices. */
export function SandboxGrantCard({
  grant,
  starters,
  busy,
  error,
  onAnswer,
  showTitle = true,
}: SandboxGrantCardProps) {
  const mode = t(capabilityModeKey(grant.capability))
  const reason = grant.helperReason.trim()
  const clippedReason = reason.length > REASON_LIMIT ? `${reason.slice(0, REASON_LIMIT)}...` : reason

  return (
    <section
      className="a-card is-approval"
      tabIndex={0}
      aria-label={grant.title || t('grants_title')}
      onKeyDown={(e) =>
        handleApprovalKeyDown(e, {
          busy,
          onDecline: () => onAnswer({ action: 'dismiss' }),
          onAllow: () => onAnswer({ action: 'approve' }),
        })
      }
    >
      {showTitle && <p className="text-xs font-semibold">{grant.title || t('grants_title')}</p>}
      <blockquote className="a-quote" data-testid="grant-resource">
        <span className="a-cap a-muted">{mode}</span>{' '}
        <code className="a-mono">{grant.resource}</code>
      </blockquote>
      <div className="flex flex-col gap-1">
        {grant.taskId && (
          <div className="a-drow">
            <span>{t('grants_task_label')}</span>
            <span className="a-mono">{grant.taskId}</span>
          </div>
        )}
        {grant.repo && (
          <div className="a-drow">
            <span>{t('grants_repo_label')}</span>
            <span className="a-mono">{grant.repo}</span>
          </div>
        )}
        <p className="a-cap a-muted" data-testid="grant-expiry">
          {t('grants_expires_day')}
        </p>
      </div>
      {clippedReason && (
        <div className="flex flex-col gap-1" data-testid="grant-helper-reason">
          <p className="a-cap a-muted">{t('grants_helper_words')}</p>
          <blockquote className="a-quote a-muted">{clippedReason}</blockquote>
        </div>
      )}
      <SandboxGrantActions grant={grant} starters={starters} busy={busy} onAnswer={onAnswer} />
      {error && <p role="alert">{error}</p>}
    </section>
  )
}
