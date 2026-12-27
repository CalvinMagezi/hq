// The talk window over sample data, for looking at it with no app behind it: `?scene=` picks one of the
// scenes below. Dev only.
import { startPage } from '../src/talk/page'
import type { Push, Shown, Status } from '../src/talk/types'

const ready: Status = {
  in_build: true,
  parts: { ready: true, total: 602_042_405, fetched: 602_042_405 },
  to_fetch: { careful: 0, small: 57_267_600 },
  fetching: false,
  no_parts: null,
  thinks: { is: 'with', model: 'gemma4:e4b' },
  hub: 'ready',
  going: false,
  choices: { voice: 0, ears: 'nemotron', listening: 'auto', lend: false },
  usual: { answers: 50, half_within: 1140, most_within: 2210 },
}
const first: Status = {
  ...ready,
  parts: { ready: false, total: 602_042_405, fetched: 0 },
  to_fetch: { careful: 602_042_405, small: 195_364_954 },
  thinks: { is: 'no_model', get: 'gemma4:e4b' },
  usual: null,
}
const scenes: Record<string, [Status, Shown[]]> = {
  ready: [ready, []],
  first: [first, []],
  fetching: [{ ...first, fetching: true, parts: { ready: false, total: 602_042_405, fetched: 240_000_000 }, hub: 'sign_in', thinks: { is: 'no_server' } }, []],
  opening: [ready, [{ show: 'level', value: 0 }]],
  talk: [
    ready,
    [
      { show: 'ready', microphone: 'm', speaker: 's', earbuds: true },
      { show: 'line', n: 1, who: 'owner', text: 'What have I got tomorrow?' },
      { show: 'line', n: 2, who: 'hq', text: 'Lunch with Ruth at one, and nothing else.' },
      { show: 'line', n: 3, who: 'owner', text: 'Can you ask someone to compare the three solar quotes and write it up?' },
      { show: 'handed', job: { id: '3', words: 'Can you ask someone to compare the three solar quotes and write it up?' } },
      { show: 'line', n: 4, who: 'hq', text: "I'm on it. I'll tell you when it's ready." },
      { show: 'line', n: 5, who: 'owner', text: 'And send the November invoice.' },
      { show: 'handed', job: { id: '5', words: 'And send the November invoice.' } },
      { show: 'news', job: '5', came: 'needs_tap' },
      { show: 'state', state: 'speaking' },
      { show: 'saying', text: 'The invoice is ready, and it needs your tap before it goes out.' },
    ],
  ],
  listening: [
    ready,
    [
      { show: 'ready', microphone: 'm', speaker: 's', earbuds: true },
      { show: 'off_record', on: true },
      { show: 'level', value: 55 },
      { show: 'partial', text: 'I have been thinking about the' },
      { show: 'note', note: 'no_hq' },
    ],
  ],
  over: [ready, [{ show: 'line', n: 1, who: 'owner', text: 'Hello' }, { show: 'ended', how: { how: 'saved' } }]],
  failed: [ready, [{ show: 'ended', how: { how: 'failed', why: 'silent' } }]],
}
const [status, pushes] = scenes[new URLSearchParams(location.search).get('scene') ?? 'ready'] ?? scenes.ready!

startPage({
  status: async () => status,
  fetch: async () => {},
  stopFetching: async () => {},
  choose: async () => {},
  lend: async () => {},
  begin: async () => {},
  act: async () => true,
  forget: async () => {},
  openHq: async () => {},
  onPush: (handler: (push: Push) => void) => setTimeout(() => pushes.forEach(handler), 50),
})
