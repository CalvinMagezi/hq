// What HQ says about an item that waits for the owner (`crates/hq-web/src/waiting.rs`). HQ decides the kind,
// the buttons and what each one calls; the screens draw them.

export type WaitingKind =
  | 'approval'
  | 'connector'
  | 'ask'
  | 'helper_prompt'
  | 'sandbox_grant'
  | 'handoff'
  | 'desk_cap'
  | 'paused_helper'
  | 'task_review'
  | 'secret'
  | 'sign_in'
  | 'pairing'
  | 'reminder'
  | 'other'

export type WaitingCall =
  | { type: 'action'; action: string }
  | { type: 'dialog'; choice: 'approve' | 'decline' }
  | { type: 'ask'; ask_id: string; answers: Record<string, unknown> }
  | { type: 'sign_out'; device_id: string }
  | { type: 'open' }

export interface WaitingButton {
  label: string
  tone: 'primary' | 'secondary' | 'danger'
  call: WaitingCall
}

/** The message an approval would send: who it goes to and its first two lines. */
export interface WaitingQuote {
  to?: string
  lines: string[]
  /** The message goes on past the lines. */
  more: boolean
}

export interface Waiting {
  kind: WaitingKind
  /** In the order to draw them: the safe answer first. */
  buttons: WaitingButton[]
  /** A closed card may carry the buttons that answer; otherwise it offers Open. */
  quick: boolean
  /** Work is held until it is answered, so it raises the tray. */
  blocks: boolean
  quote?: WaitingQuote
  expires_at: string | null
  topic_id: string | null
}
