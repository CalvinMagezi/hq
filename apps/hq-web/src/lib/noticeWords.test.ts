import { expect, test } from 'bun:test'
import { noticeWords } from './noticeWords'

const open = '----- session output -----'
const close = '----- end session output -----'
const stuck = `Session hs-1 on studio has shown the same screen for 12 minutes and is not at a prompt HQ can read. It may wait for a key, or a command may have hung:\n${open}\n$ make all\nRead it with \`harness_session_logs\`.\n${close}\nRead it with \`harness_session_logs\`, press a key with \`harness_session_send\`, or end it with \`harness_session_stop\`. HQ already sent it one redirect and the screen did not move.`

test('a row says what happened, without the session id, the tools or the quoted screen', () => {
  expect(noticeWords(stuck, true)).toBe(
    'On studio, it has shown the same screen for 12 minutes and is not at a prompt HQ can read. It may wait for a key, or a command may have hung. HQ already sent it one redirect and the screen did not move.',
  )
})

test('the page keeps the quoted screen exactly as it was', () => {
  const page = noticeWords(stuck)
  expect(page).toContain('hung:\n\n$ make all\nRead it with `harness_session_logs`.\n\nHQ already sent')
  expect(page).not.toContain('-----')
})

test('a sign-in notice keeps what to fix and drops the tool', () => {
  const text =
    'Session hs-2 on local stopped at an authentication or API error, so nothing ran. Fix the login or key on that machine, then resume it with `harness_session_resume`. Its screen is in `harness_session_logs`. Task: HQ-4 Ship it'
  expect(noticeWords(text, true)).toBe(
    'On this computer, it stopped at an authentication or API error, so nothing ran. Fix the login or key on that machine, then continue the helper. Task: HQ-4 Ship it',
  )
})

test('an ended helper says what it did, not its token', () => {
  const text =
    'It ran for 4 minutes.\n\nWrote the report and stopped.\n\nSession `hs-3` (claude-code) exited. Resume token saved.\nContinue it with `harness_session_resume` on session `hs-3`.\nIts worktree /srv/app/.w was kept: it has changes nobody committed. `harness_session_resume` continues there.'
  expect(noticeWords(text)).toBe('It ran for 4 minutes.\n\nWrote the report and stopped.\n\nIts worktree /srv/app/.w was kept: it has changes nobody committed.')
})

test('any other notice is left alone', () => {
  const text = 'Session notes on coffee are ready.\n  - one: two.  three'
  expect(noticeWords(text)).toBe(text)
  expect(noticeWords(text, true)).toBe(text)
})
