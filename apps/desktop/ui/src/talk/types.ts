// What the app says to the talk window, as `hq_desktop::talk` and `hq_talk::session` write it.

export type Ears = 'nemotron' | 'kroko'
export type Listening = 'auto' | 'earbuds' | 'speaker'
export type Trouble = 'parts' | 'no_microphone' | 'silent' | 'no_speaker' | 'voice'
export type Slip = 'no_answer' | 'no_line' | 'no_hq' | 'not_handed'
export type Came = 'done' | 'failed' | 'needs_tap'
export type NoParts = 'no_room' | 'no_network' | 'wrong' | 'not_kept'
export type NoTalk = 'going' | 'not_in_build' | 'parts' | 'no_model' | 'no_server' | 'sign_in' | 'no_hq' | 'old_hq' | 'voice'

export interface Have {
  ready: boolean
  total: number
  fetched: number
}

export interface Status {
  in_build: boolean
  parts: Have
  to_fetch: { careful: number; small: number }
  fetching: boolean
  no_parts: NoParts | null
  thinks: { is: 'with'; model: string } | { is: 'no_model'; get: string } | { is: 'no_server' }
  hub: 'ready' | 'sign_in' | 'away'
  going: boolean
  choices: { voice: number; ears: Ears; listening: Listening; lend: boolean }
  usual: { answers: number; half_within: number; most_within: number } | null
}

export type Ended = { how: 'saved' } | { how: 'nothing' } | { how: 'not_saved' } | { how: 'failed'; why: Trouble }

/** Something in HQ that waits for the person. With a `question` its options can be pressed here. */
export interface Card {
  id: string
  title: string
  about: string
  question: { text: string; options: { id: string; label: string }[] } | null
  declines: boolean
  new: boolean
}

/** The notes of a plan being thought through. */
export interface Plan {
  about: string
  goal: string
  decided: string[]
  steps: string[]
  open: string[]
}

export type Shown =
  | { show: 'ready'; microphone: string; speaker: string; earbuds: boolean }
  | { show: 'state'; state: 'listening' | 'thinking' | 'speaking' }
  | { show: 'partial'; text: string }
  | { show: 'level'; value: number }
  | { show: 'line'; n: number; who: 'owner' | 'hq'; text: string }
  | { show: 'saying'; text: string }
  | { show: 'looking'; words: string }
  | { show: 'handed'; job: { id: string; words: string } }
  | { show: 'news'; job: string; came: Came }
  | { show: 'dropped'; job: string }
  | { show: 'waiting'; cards: Card[]; named: string[] }
  | { show: 'muted'; on: boolean }
  | { show: 'off_record'; on: boolean }
  | { show: 'plan'; on: boolean; plan: Plan }
  | { show: 'waited'; waits: Record<string, number> }
  | { show: 'note'; note: Slip }
  | { show: 'closing' }
  | { show: 'ended'; how: Ended }

export type Push = Shown | { parts: Have } | { look: boolean }

export type Act =
  | { act: 'type'; text: string }
  | { act: 'quiet' }
  | { act: 'mute'; on: boolean }
  | { act: 'off_record'; on: boolean }
  | { act: 'pick'; card: string; option: string }
  | { act: 'decline'; card: string }
  | { act: 'plan'; on: boolean }
  | { act: 'end' }

/** What the page asks of the app. */
export interface Backend {
  status(): Promise<Status>
  fetch(): Promise<void>
  stopFetching(): Promise<void>
  choose(voice: number, ears: Ears, listening: Listening): Promise<void>
  /** Lets talks on the phone think with this computer's model. */
  lend(on: boolean): Promise<void>
  begin(): Promise<void>
  act(act: Act): Promise<boolean>
  forget(): Promise<void>
  openHq(waiting: boolean): Promise<void>
  onPush(handler: (push: Push) => void): void
}
