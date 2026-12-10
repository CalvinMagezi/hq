// Building window: tabs, icons and live wiring over the Rust commands.
// Everything the other device or HQ tells us goes into the page with textContent, never as markup.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { t } from '../../../hq-web/src/strings'
import { icon, type IconName } from './terminals/icons'
import { onShown, visibleOnly } from './visible'
import { $, guarded, initToast, message, toast } from './hub/dom'
import { refreshHost, wireHost } from './hub/host'
import { refreshDevices, refreshShare, wireDevices } from './hub/devices'
import { refreshAgents, refreshHelpers, wireStaff } from './hub/staff'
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

async function refresh() {
  const visible = TABS.find((tab) => !$(`tab-${tab}`).hidden) ?? 'computer'
  const computer = async () => {
    await refreshHost()
    await refreshAgents()
  }
  const rules = () => guarded('notice-warning', refreshNotices)
  const work: Record<TabName, () => Promise<void>> = {
    computer,
    devices: refreshDevices,
    helpers: refreshHelpers,
    rules,
  }
  try {
    await work[visible]()
  } catch (e) {
    toast(visible === 'helpers' ? t('hh_error', { error: message(e) }) : message(e))
  }
}

initToast()
document.querySelectorAll<HTMLButtonElement>('nav [data-tab]').forEach((b) =>
  b.addEventListener('click', () => showTab(b.dataset.tab as TabName)),
)
renderTabIcons('computer')
wireHost()
wireDevices(() => showTab('helpers'))
wireStaff(() => showTab('computer'))
wireNotices()

// A hidden window does not poll; it looks at once when it is shown again.
window.setInterval(visibleOnly(document, () => void refresh()), POLL_MS)
onShown(document, () => void refresh())
void listen('state-changed', () => void refresh())
void listen<string[]>('claude-entries-moved', (e) => toast(t('hub_claude_moved', { names: e.payload.join(', ') })))
void listen<string>('link-failed', (e) => toast(e.payload))
void invoke<string | null>('startup_warning').then((w) => {
  if (w) $('host-error').textContent = w
})
void refresh()
