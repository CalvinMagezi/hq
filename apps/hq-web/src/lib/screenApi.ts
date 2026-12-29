// The owner's computers' screens: which there are, one picture, and clicks and keys (screen_api.rs).
import { hqJson } from './hqAuth'

export interface ScreenDisplay {
  index: number
  width: number
  height: number
  main: boolean
}

/** A phone plugged into a computer, or paired with it over Wi-Fi. */
export interface ScreenPhone {
  serial: string
  model: string
  state: 'ready' | 'unauthorized' | 'offline'
  /** A PIN is stored for it, so its lock screen can be opened from here. */
  unlock?: boolean
}

/** An unlock made from afar: when (unix seconds), by which device, and of which phone if it was one. */
export interface ScreenUnlockRecord {
  at: number
  from: string
  phone?: string
}

export interface ScreenComputer {
  host: string
  reachable: boolean
  supported: boolean
  platform?: string
  displays?: ScreenDisplay[]
  can_look?: boolean
  can_act?: boolean
  missing?: string[]
  note?: string
  can_copy?: boolean
  unlock?: boolean
  /** Left out where the computer cannot tell. */
  locked?: boolean
  power?: { on_charger?: boolean; battery_percent?: number }
  /** How soon it sleeps by itself, when it can tell that it will. */
  sleeps_in_secs?: number
  /** The latest first. */
  unlocks?: ScreenUnlockRecord[]
  phones?: ScreenPhone[]
  /** `adb` is there, so a phone can be added to it with no cable. */
  adb?: boolean
  /** The phone it runs on was added before and is lost, which is what restarting the phone does. */
  restore?: boolean
}

export interface ScreenPicture {
  display: number
  width: number
  height: number
  etag: string
  unchanged: boolean
  jpeg_b64?: string
  /** A live answer: held until something changed, and sent as the parts that did. */
  live?: boolean
  patches?: { x: number; y: number; jpeg_b64: string }[]
}

export type ScreenButton = 'left' | 'right' | 'middle'
export type ScreenModifier = 'cmd' | 'ctrl' | 'alt' | 'shift'

/** What the computer is asked to do. Places are fractions of the picture, 0 to 1. */
export type ScreenAction =
  | { type: 'move'; x: number; y: number }
  | { type: 'click'; x: number; y: number; button?: ScreenButton; first?: number; mods?: ScreenModifier[] }
  | { type: 'drag'; x: number; y: number; to_x: number; to_y: number; button?: ScreenButton }
  | { type: 'scroll'; x: number; y: number; dx: number; dy: number }
  | { type: 'type'; text: string }
  | { type: 'key'; key: string; mods?: ScreenModifier[] }

const at = (host: string) => `/api/screen/${encodeURIComponent(host)}`

export const fetchScreens = () => hqJson<{ computers: ScreenComputer[] }>('/api/screen')

export interface LookAsk {
  phone?: string
  display?: number
  max_width: number
  quality?: number
  since?: string
  patches?: boolean
  wait_ms?: number
}

export const lookAtScreen = (host: string, ask: LookAsk) =>
  hqJson<ScreenPicture>(`${at(host)}/look`, 'POST', ask)

export const copiedOnScreen = (host: string) => hqJson<{ text: string; cut: boolean }>(`${at(host)}/clipboard`, 'POST', {})

export const unlockScreen = (host: string, phone?: string) => hqJson<{ was_locked: boolean }>(`${at(host)}/unlock`, 'POST', { phone })

/** Joins the phone a computer runs on again, once Wireless debugging is back on. */
export const restorePhone = (host: string) => hqJson<{ serial: string }>(`${at(host)}/phone/restore`, 'POST', {})

/** HQ stays out of the app now in front on that phone, from then on. */
export const keepHqOut = (host: string, phone: string) => hqJson<{ app: string }>(`${at(host)}/keep-out`, 'POST', { phone })

/** What the phone's Wireless debugging screen shows. A phone paired before needs only the address. */
export const addPhone = (host: string, ask: { address: string; pair_port: string; code: string }) =>
  hqJson<{ serial: string; this_phone: boolean }>(`${at(host)}/phone`, 'POST', ask)

/** A screen HQ or an agent is using now (screen_api.rs, hq_tools::computer_screen::Watched). */
export interface WatchedScreen {
  /** What the Screen page is opened on: the computer, or the computer and the phone. */
  id: string
  host: string
  phone?: string
  who: string
  step: string
  before?: string
  /** Where the last click landed, as fractions of the picture. */
  click?: [number, number]
  display?: number
  seq: number
  /** How long until this is over if nothing else happens. */
  quiet_in_ms: number
}

export const fetchScreenActivity = () => hqJson<{ screens: WatchedScreen[] }>('/api/screen/activity')

export const stopScreen = (host: string) => hqJson<{ stopped: boolean }>(`${at(host)}/stop`, 'POST', {})

export const actOnScreen = (host: string, display: number | undefined, actions: ScreenAction[], phone?: string) =>
  hqJson<{ done: number }>(`${at(host)}/act`, 'POST', { phone, display, actions })
