import { Link } from '@tanstack/react-router'
import { Activity, AlarmClock, Archive, Bell, Brain, CheckSquare, ChevronRight, Terminal, Clock, Code, Folder, Gauge, KeyRound, Lock, LogOut, MessageSquare, Monitor, ScreenShare, Send, ShieldCheck, Smartphone, SquareTerminal, BarChart3, Vault, type LucideIcon } from 'lucide-react'
import { leaveMirror, mirrorLinkLine, useMirrored, useMirrorLink } from '~/lib/mirror'
import { settingsGroups, type WhereHqRuns } from '~/lib/settingsGroups'
import { t, type StringKey } from '~/strings'

const ROW_ICONS: Record<string, LucideIcon> = {
  notifications: Bell,
  time: Clock,
  version: Monitor,
  data: BarChart3,
  signout: LogOut,
  keys: KeyRound,
  messaging: MessageSquare,
  devices: Smartphone,
  github: Code,
  spending: Gauge,
  safety: ShieldCheck,
  folders: Folder,
  access: Lock,
  lockbox: Vault,
  activity: Activity,
  memory: Brain,
  backup: Archive,
  work_tasks: CheckSquare,
  work_helpers: Terminal,
  work_reminders: AlarmClock,
  work_screen: ScreenShare,
  work_terminals: SquareTerminal,
  work_send: Send,
}

/** What a row is for, under its name, where the name alone does not say. */
const ROW_HINTS: Record<string, StringKey> = { work_tasks: 'trail_work_tasks', work_helpers: 'trail_work_helpers' }

interface Props extends WhereHqRuns {
  /** The words at the right of a row, by row id. */
  trailing: Partial<Record<string, string>>
  /** Rows shown amber, by row id (H4). */
  needsLook?: string[]
  onSignOut: () => void
  /** The window shows HQ on a paired phone: these are the phone's settings. */
  phone?: boolean
}

/** The four groups as a list; at every width it is the index of Settings. */
export function SettingsHome({ lite, hub, phone, trailing, needsLook = [], onSignOut }: Props) {
  const mirrored = useMirrored()
  const link = useMirrorLink()
  return (
    <div className="st-home">
      {mirrored && (
        <div className="st-note">
          <p className="a-body">{t('mirror_note')}</p>
          {link && <p className="a-muted a-body-sm">{mirrorLinkLine(link)}</p>}
          <div className="a-card-actions">
            <button type="button" className="a-btn quiet compact" onClick={leaveMirror}>
              {t('mirror_leave')}
            </button>
            <button type="button" className="a-btn quiet compact" onClick={() => window.location.reload()}>
              {t('mirror_reload')}
            </button>
          </div>
        </div>
      )}
      {phone && (
        <div className="st-note">
          <p className="a-body">{t('hub_note_phone')}</p>
          <p className="a-muted a-body-sm">{t('hub_note_phone_own')}</p>
        </div>
      )}
      {settingsGroups({ lite, hub }).map((group) => (
        <section key={group.id} aria-labelledby={`group-${group.id}`}>
          <h2 id={`group-${group.id}`} className="a-grp">
            {t(group.label)}
          </h2>
          {group.id === 'browser' && hub && <p className="a-muted a-body-sm st-note">{t('hub_shown_by')}</p>}
          <div className="a-set">
            {group.rows.map((row) => {
              const Icon = ROW_ICONS[row.id]
              const under = trailing[row.id] ?? (ROW_HINTS[row.id] && t(ROW_HINTS[row.id]))
              const inner = (
                <>
                  {Icon && (
                    <span className="a-muted st-ic">
                      <Icon className="a-ic" aria-hidden="true" />
                    </span>
                  )}
                  <div className="a-li-main">
                    <b>{t(row.label)}</b>
                    {under && <span className={needsLook.includes(row.id) ? 'a-warn-t' : undefined}>{under}</span>}
                  </div>
                  <ChevronRight className="a-ic a-muted" aria-hidden="true" />
                </>
              )
              return row.path ? (
                <Link key={row.id} to={row.path} className="a-li" activeProps={{ 'aria-current': 'true' }}>
                  {inner}
                </Link>
              ) : (
                <button key={row.id} type="button" className="a-li" onClick={onSignOut}>
                  {inner}
                </button>
              )
            })}
          </div>
        </section>
      ))}
      {lite && <p className="a-muted a-body-sm st-note">{t('lite_only')}</p>}
    </div>
  )
}
