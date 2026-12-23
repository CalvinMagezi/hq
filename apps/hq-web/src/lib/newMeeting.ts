import type { QueryClient } from '@tanstack/react-query'
import type { useNavigate } from '@tanstack/react-router'
import { newMeetingNote } from '~/lib/vaultApi'
import { vaultKeys } from '~/lib/queries'
import { toastAlert } from '~/lib/toast'
import { t } from '~/strings'

/** The note that was asked to open ready to type, once. */
let editing: string | null = null

export const wantsEdit = (path: string): boolean => editing === path

export function clearEdit(path: string): void {
  if (editing === path) editing = null
}

/** Makes the note of the meeting on now (or finds it) and opens it in the editor. */
export async function openNewMeeting(navigate: ReturnType<typeof useNavigate>, client: QueryClient): Promise<void> {
  try {
    const { path } = await newMeetingNote()
    editing = path
    void client.invalidateQueries({ queryKey: vaultKeys.all })
    await navigate({ to: '/notes/$', params: { _splat: path } })
  } catch {
    toastAlert(t('notes_new_meeting_fail'))
  }
}

/** Where to put the cursor: on the empty line under `heading`, or -1 when it is not there. */
export function caretUnder(text: string, heading: string): number {
  const at = `\n${text}`.indexOf(`\n${heading}\n`)
  if (at < 0) return -1
  const after = at + heading.length + 1
  return text[after] === '\n' ? after + 1 : after
}
