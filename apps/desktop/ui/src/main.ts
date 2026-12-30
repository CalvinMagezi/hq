// Building window: tabs, icons and live wiring over the Rust commands.
// Everything the other device or HQ tells us goes into the page with textContent, never as markup.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { t } from '../../../hq-web/src/strings'
import { icon, type IconName } from './terminals/icons'
import { onShown, visibleOnly } from './visible'
import { $, clearToast, el, guarded, initToast, message, toast } from './hub/dom'
import { refreshHost, wireHost } from './hub/host'
import { refreshDevices, refreshShare, wireDevices } from './hub/devices'
import { refreshHelpers, wireStaff } from './hub/staff'
import { refreshNotices, wireNotices } from './hub/notices'

const TABS = ['computer', 'devices', 'helpers', 'rules'] as const
type TabName = (typeof TABS)[number]

const TAB_ICON: Record<TabName, IconName> = {
  computer: 'computer',
  devices: 'phone',
  helpers: 'staff',
  rules: 'rules',
}
const TAB_ICON_SIZE = 16
const POLL_MS = 3000

function renderTabIcons(selected: TabName) {
  for (const tab of TABS) {
    const slot = document.querySelector<HTMLElement>(`nav [data-tab="${tab}"] .hub-tab-ico`)
    slot?.replaceChildren(icon(document, TAB_ICON[tab], TAB_ICON_SIZE, tab === selected))
  }
}

function showTab(name: TabName) {
  for (const tab of TABS) {
    $(`tab-${tab}`).hidden = tab !== name
    document.querySelector(`nav [data-tab="${tab}"]`)?.setAttribute('aria-selected', String(tab === name))
  }
  renderTabIcons(name)
  // Asking Ollama about every model is slow, so it happens on opening the tab and on request.
  if (name === 'devices') void guarded('share-warning', refreshShare)
  void refresh()
}

const LOOK: Record<TabName, () => Promise<void>> = {
  computer: refreshHost,
  devices: refreshDevices,
  helpers: refreshHelpers,
  rules: refreshNotices,
}
// A look under way, by tab, and whether something changed since it began. Two looks at once could draw the older
// answer last, and a slow one would have the next pile up behind it.
const looking = new Map<TabName, { again: boolean }>()
// What the last look failed with. It is said once, not every three seconds, and goes when a look works again.
let fault = ''

async function refresh(tick = false) {
  const tab = TABS.find((name) => !$(`tab-${name}`).hidden) ?? 'computer'
  const running = looking.get(tab)
  if (running) {
    running.again ||= !tick
    return
  }
  const mine = { again: false }
  looking.set(tab, mine)
  try {
    await LOOK[tab]()
    if (tab === 'computer') $('tab-computer').classList.add('is-read')
    if (fault) clearToast(fault)
    fault = ''
  } catch (e) {
    const text = tab === 'helpers' ? t('hh_error', { error: message(e) }) : message(e)
    if (tab === 'computer' && !$('tab-computer').classList.contains('is-read')) sayUnread(text)
    else if (text !== fault) toast(text)
    fault = text
  } finally {
    looking.delete(tab)
    if (mine.again) void refresh()
  }
}

/** Before anything was read there is nothing else on the card, so the fault is said there and not in a notice. */
function sayUnread(why: string) {
  $('hub-title').textContent = t('hub_unread_title')
  $('hub-status').textContent = t('hub_unread_state')
  $('hub-lines').replaceChildren(el('p', why), el('p', t('hub_unread_retry')))
}

/** The arrow keys move along the tabs, as in every other row of tabs. */
function onTabKey(e: KeyboardEvent) {
  const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0
  if (!step) return
  const tabs = [...document.querySelectorAll<HTMLButtonElement>('nav [data-tab]')]
  const next = tabs[(tabs.indexOf(e.currentTarget as HTMLButtonElement) + step + tabs.length) % tabs.length]
  next.focus()
  next.click()
}

initToast()
// Said until the first answer is in.
$('hub-title').textContent = t('hub_first_look_title')
$('hub-status').textContent = t('hub_first_look')
document.querySelectorAll<HTMLButtonElement>('nav [data-tab]').forEach((b) => {
  b.addEventListener('click', () => showTab(b.dataset.tab as TabName))
  b.addEventListener('keydown', onTabKey)
})
renderTabIcons('computer')
wireHost(() => showTab('helpers'))
wireDevices(() => showTab('helpers'))
wireStaff(() => showTab('computer'))
wireNotices()

// A hidden window does not poll; it looks at once when it is shown again.
window.setInterval(visibleOnly(document, () => void refresh(true)), POLL_MS)
onShown(document, () => void refresh())
void listen('state-changed', () => void refresh())
void listen<string[]>('claude-entries-moved', (e) => toast(t('hub_claude_moved', { names: e.payload.join(', ') })))
void listen<string>('link-failed', (e) => toast(e.payload))
void invoke<string | null>('startup_warning').then((w) => {
  if (w) $('host-error').textContent = w
})
void refresh()
