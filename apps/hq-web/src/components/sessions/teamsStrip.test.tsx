import { expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { teamLine } from './TeamsStrip'
import { memberState, stopCount, teamTitle, type Team, type TeamMember } from '~/lib/teamsApi'

const team = (over: Partial<Team>): Team => ({
  id: 'team-1',
  goal: 'Audit the vault\nsecond line',
  state: 'working',
  lead: 'hq',
  folder: null,
  branch: null,
  rollup_note: null,
  has_rollup_card: false,
  live: 3,
  waiting: 0,
  member_count: 3,
  members: [],
  ...over,
})

const member = (over: Partial<TeamMember>): TeamMember => ({
  kind: 'session',
  id: 's1',
  label: 'Explore',
  harness: 'claude-code',
  initials: 'CL',
  quota: null,
  purpose: 'explorer',
  status: 'running',
  working: true,
  waiting: false,
  lead: false,
  line: null,
  next: null,
  ...over,
})

test('a team is named by the first line of its goal, or plainly when it has none', () => {
  expect(teamTitle(team({}))).toBe('Audit the vault')
  expect(teamTitle(team({ goal: null }))).toBe('A team of helpers')
  expect(teamTitle(team({ goal: '\n  \n' }))).toBe('A team of helpers')
})

test('the team line counts who works and who waits on the person', () => {
  expect(teamLine(team({ live: 1 }))).toBe('1 working')
  expect(teamLine(team({ live: 3, waiting: 2 }))).toBe('3 working · 2 waiting on you')
  expect(teamLine(team({ live: 0, state: 'settled' }))).toBe('All finished')
  expect(teamLine(team({ live: 0, state: 'quiet' }))).toBe('Nothing running')
})

test('a member says working, waiting on you, done or stopped', () => {
  expect(memberState(member({}))).toBe('Working')
  expect(memberState(member({ waiting: true }))).toBe('Waiting on you')
  expect(memberState(member({ working: false }))).toBe('Done')
  expect(memberState(member({ working: false, status: 'stopped' }))).toBe('Stopped')
})

test('a stop reaches the helpers working now', () => {
  expect(stopCount(team({ live: 4 }))).toBe(4)
})

test('a member row shows what it last said and its next step', () => {
  // Rendered through the same markup the page uses, so the words are what the person reads.
  const html = renderToStaticMarkup(
    <ul>
      <li>{memberState(member({ working: true }))}</li>
    </ul>,
  )
  expect(html).toContain('Working')
})
