// Every screen there is to show: each computer's own, and the phones plugged into it.
import type { ScreenComputer, ScreenDisplay } from './screenApi'

/** The phone HQ itself runs on, shown by the HQ app's screen service (hq_tools::phone_app). */
export const THIS_PHONE = 'this-phone'

export interface ScreenTarget {
  /** What the address bar holds: the computer, or the computer and the phone. */
  id: string
  host: string
  /** The phone's serial, when this is a phone. */
  phone?: string
  /** The phone's model, when this is a phone. */
  model?: string
  android: boolean
  platform?: string
  displays: ScreenDisplay[]
  canAct: boolean
  /** What was copied there can be fetched. */
  canCopy?: boolean
  /** A password (a phone: its PIN) is stored, so its lock screen can be opened from here. */
  canUnlock?: boolean
}

export function screenTargets(computers: ScreenComputer[]): ScreenTarget[] {
  const own = computers
    .filter((c) => c.supported)
    .map((c) => ({ id: c.host, host: c.host, android: c.platform === 'android', platform: c.platform, displays: c.displays ?? [], canAct: c.can_act !== false, canCopy: c.can_copy === true, canUnlock: c.unlock === true }))
  const phones = computers.flatMap((c) =>
    (c.phones ?? [])
      .filter((p) => p.state === 'ready')
      .map((p) => ({ id: `${c.host}/${p.serial}`, host: c.host, phone: p.serial, model: p.model, android: true, platform: 'android', displays: [], canAct: true, canUnlock: p.unlock === true })),
  )
  return [...own, ...phones]
}
