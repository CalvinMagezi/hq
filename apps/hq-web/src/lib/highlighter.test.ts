import { describe, expect, test } from 'bun:test'
import { highlightCode, loadHighlighter } from './highlighter'

// Every name a fence or a file ending asks for, short names included.
const NAMES = [
  'javascript', 'js', 'typescript', 'ts', 'tsx', 'jsx', 'json', 'yaml', 'yml', 'bash', 'sh', 'shell',
  'markdown', 'md', 'python', 'py', 'go', 'rust', 'rs', 'html', 'css', 'sql',
]

describe('highlighter', () => {
  test('colours every language the chat and the file viewer ask for', async () => {
    expect(await loadHighlighter()).not.toBeNull()
    for (const lang of NAMES) expect(highlightCode('a = 1', lang), lang).toContain('<pre class="shiki')
  })

  test('plain text is drawn, an unknown language is left to the caller', async () => {
    await loadHighlighter()
    expect(highlightCode('<b>', 'text')).toContain('&#x3C;b>')
    expect(highlightCode('a', 'cobol')).toBeNull()
  })
})
