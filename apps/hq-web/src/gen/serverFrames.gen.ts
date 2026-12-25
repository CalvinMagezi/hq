// Generated from crates/hq-core/src/frames.rs. Do not edit. Regenerate with:
// HQ_WRITE_FRAMES=1 cargo test -p hq-core --test frames_generated

export interface TurnStartFrame {
  type: 'turn_start'
  thread_id?: string
  user_message?: unknown
  recorded_via?: string
  client_id?: string
  replace_from?: string
  source?: string
  topic?: string
  topic_chat?: unknown
}

export interface TextDeltaFrame {
  type: 'text_delta'
  thread_id?: string
  content: string
  thinking: boolean
}

export interface ReasoningDeltaFrame {
  type: 'reasoning_delta'
  thread_id?: string
  content: string
}

export interface ToolPreparingFrame {
  type: 'tool_preparing'
  thread_id?: string
  tool_call_id: string
  tool_name: string
  step?: unknown
}

export interface ToolStartFrame {
  type: 'tool_start'
  thread_id?: string
  tool_call_id: string
  tool_name: string
  args: string
  step?: unknown
}

export interface ToolProgressFrame {
  type: 'tool_progress'
  thread_id?: string
  tool_call_id: string
  message: string
}

export interface ToolEndFrame {
  type: 'tool_end'
  thread_id?: string
  tool_call_id: string
  tool_name: string
  result: string
  helpers: unknown[]
}

export interface AdvisorStartFrame {
  type: 'advisor_start'
  thread_id?: string
  call_id: string
  advisor: string
  family: string
  lens: string
}

export interface AdvisorEndFrame {
  type: 'advisor_end'
  thread_id?: string
  call_id: string
  advisor: string
  family: string
  lens: string
  verdict: string
  headline: string
  points: string[]
  blind_spots: string[]
  duration_ms: number
}

export interface StepCreditsFrame {
  type: 'step_credits'
  thread_id?: string
  turn: number
  delta?: number
}

export interface FailedFrame {
  type: 'error'
  thread_id?: string
  content: string
}

export interface TurnEndFrame {
  type: 'turn_end'
  thread_id?: string
  message_id?: string
  stopped?: boolean
  waiting_for_owner?: boolean
  for_owner?: boolean
  needs_owner?: boolean
  pulse_try?: number
  topic_chat?: unknown
}

export interface ReplyNoticeFrame {
  type: 'reply_notice'
  thread_id?: string
  count: number
  needs: boolean
  topic?: unknown
}

export interface StreamUpdateFrame {
  type: 'stream_update'
  thread_id?: string
  stream_thread_id: string
  message_id: string
  title: string
  status: string
  client_id?: string
  user_message?: unknown
  reply?: unknown
}

export interface ThreadTitleFrame {
  type: 'thread_title'
  thread_id?: string
  title: string
}

export interface ThreadPrivateFrame {
  type: 'thread_private'
  thread_id?: string
  private: boolean
}

export interface MessageStarredFrame {
  type: 'message_starred'
  thread_id?: string
  message_id: string
  starred_at?: string
}

export interface ChatRejectedFrame {
  type: 'chat_rejected'
  thread_id?: string
  client_id?: string
  reason: string
  running: boolean
  locked?: boolean
  affected?: unknown
}

export interface ChatDuplicateFrame {
  type: 'chat_duplicate'
  thread_id?: string
  client_id: string
  message_id?: string
}

export interface SteerAcceptedFrame {
  type: 'steer_accepted'
  thread_id?: string
  client_id?: string
  content: string
  recorded_via?: string
}

export interface SteerAppliedFrame {
  type: 'steer_applied'
  thread_id?: string
  user_message?: unknown
  recorded_via?: string
  client_id?: string
  source?: string
  topic?: string
}

export interface SubagentStartFrame {
  type: 'subagent_start'
  thread_id?: string
  run?: unknown
}

export interface SubagentEndFrame {
  type: 'subagent_end'
  thread_id?: string
  run_id?: string
  state?: string
  run?: unknown
}

export interface ReplySoFarFrame {
  type: 'reply_so_far'
  thread_id?: string
  running: boolean
  content?: string
  message_id?: string
}

export interface StreamLagFrame {
  type: 'stream_lag'
  skipped: number
}

export interface SessionsSyncFrame {
  type: 'sessions:sync'
  thread_id?: string
}

export interface RelayMessageFrame {
  type: 'relay_message'
  thread_id?: string
  message_id: string
  platform: string
  recorded_via?: string
  external_id?: string
  role: string
  content: string
  created_at: string
}

export type ServerFrame =
  | TurnStartFrame
  | TextDeltaFrame
  | ReasoningDeltaFrame
  | ToolPreparingFrame
  | ToolStartFrame
  | ToolProgressFrame
  | ToolEndFrame
  | AdvisorStartFrame
  | AdvisorEndFrame
  | StepCreditsFrame
  | FailedFrame
  | TurnEndFrame
  | ReplyNoticeFrame
  | StreamUpdateFrame
  | ThreadTitleFrame
  | ThreadPrivateFrame
  | MessageStarredFrame
  | ChatRejectedFrame
  | ChatDuplicateFrame
  | SteerAcceptedFrame
  | SteerAppliedFrame
  | SubagentStartFrame
  | SubagentEndFrame
  | ReplySoFarFrame
  | StreamLagFrame
  | SessionsSyncFrame
  | RelayMessageFrame

export const SERVER_FRAME_TYPES = [
  'turn_start',
  'text_delta',
  'reasoning_delta',
  'tool_preparing',
  'tool_start',
  'tool_progress',
  'tool_end',
  'advisor_start',
  'advisor_end',
  'step_credits',
  'error',
  'turn_end',
  'reply_notice',
  'stream_update',
  'thread_title',
  'thread_private',
  'message_starred',
  'chat_rejected',
  'chat_duplicate',
  'steer_accepted',
  'steer_applied',
  'subagent_start',
  'subagent_end',
  'reply_so_far',
  'stream_lag',
  'sessions:sync',
  'relay_message',
] as const satisfies readonly ServerFrame['type'][]
