// Work streams (docs/WORK_STREAMS.md): a job sent while HQ was still replying, done beside that reply in a chat of
// its own. The owner's message that started it carries its state (`meta.stream`), and so does the answer.
import { create } from 'zustand'

export const STREAM_STATUSES = ['running', 'waiting', 'done', 'failed', 'stopped'] as const
export type StreamStatus = (typeof STREAM_STATUSES)[number]

export interface StreamMark {
  threadId: string
  title: string
  status: StreamStatus
}

/** The mark on a saved message or a `stream_update` frame; anything else is not a stream. */
export function toStreamMark(raw: unknown): StreamMark | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const r = raw as Record<string, unknown>
  const status = STREAM_STATUSES.find((s) => s === r.status)
  if (typeof r.thread_id !== 'string' || r.thread_id === '' || !status) return undefined
  return { threadId: r.thread_id, title: typeof r.title === 'string' ? r.title : '', status }
}

/** The stream whose chat is open beside the main one. */
export const useStreamView = create<{ opened: StreamMark | null; open: (mark: StreamMark) => void; close: () => void }>((set) => ({
  opened: null,
  open: (opened) => set({ opened }),
  close: () => set({ opened: null }),
}))
