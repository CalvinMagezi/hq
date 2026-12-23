import { describe, expect, test } from 'bun:test'
import { caretUnder } from './newMeeting'

describe('caretUnder', () => {
  test('lands on the empty line under the heading', () => {
    const body = '## Agenda\n\n\n## Notes\n\n\n## Actions\n'
    const at = caretUnder(body, '## Notes')
    expect(body.slice(0, at)).toBe('## Agenda\n\n\n## Notes\n\n')
  })

  test('works on the first line and says when the heading is gone', () => {
    expect(caretUnder('## Notes\nx', '## Notes')).toBe(9)
    expect(caretUnder('no headings', '## Notes')).toBe(-1)
    expect(caretUnder('## Notes and more\n', '## Notes')).toBe(-1)
  })
})
