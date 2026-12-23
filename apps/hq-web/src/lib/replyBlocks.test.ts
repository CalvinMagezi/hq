import { describe, expect, it } from 'bun:test'
import { marked, type Token, type Tokens } from 'marked'
import { parseChart } from './chart'
import { noteRefFromCode } from './noteRefs'
import fixtures from '../../../../crates/hq-web/tests/fixtures/reply_blocks.json'

// The same replies the phone is tested on (ReplyBlocksFixturesTest.kt), split by the parser the web
// draws with and written down in one shape, so a difference between the two apps fails on one side.

type Item = [number, string, string]
type Block = unknown[]

const words = (s: string) => s.replace(/\s+/g, ' ').trim()

/** A list as the phone holds it: one flat run of items, broken where an item holds a code block. */
function list(token: Tokens.List, depth: number, run: Item[], out: Block[]) {
  token.items.forEach((item, i) => {
    const mark = item.task ? (item.checked ? '[x]' : '[ ]') : token.ordered ? String(Number(token.start || 1) + i) : '•'
    const own: Item = [depth, mark, '']
    run.push(own)
    for (const child of item.tokens) {
      if (child.type === 'list') list(child as Tokens.List, depth + 1, run, out)
      else if (child.type === 'text' || child.type === 'paragraph') own[2] = words(`${own[2]} ${(child as Tokens.Text).text}`)
      else if (child.type !== 'space' && child.type !== 'checkbox') {
        out.push(['list', run.splice(0)])
        block(child, out)
      }
    }
  })
}

function block(token: Token, out: Block[]) {
  switch (token.type) {
    case 'heading':
      out.push(['h', token.depth, words(token.text)])
      break
    case 'paragraph': {
      const [only] = token.tokens ?? []
      if (token.tokens?.length === 1 && only.type === 'image') out.push(['image', (only as Tokens.Image).text])
      else out.push(['p', words(token.text)])
      break
    }
    case 'blockquote':
      out.push(['quote', words((token as Tokens.Blockquote).text)])
      break
    case 'list': {
      const run: Item[] = []
      list(token as Tokens.List, 0, run, out)
      if (run.length) out.push(['list', run])
      break
    }
    case 'code':
      if (token.lang === 'chart') out.push(['chart', parseChart(token.text).ok])
      else out.push(['code', token.lang ?? '', token.text])
      break
    case 'table': {
      const table = token as Tokens.Table
      out.push([
        'table',
        table.header.map((c) => words(c.text)),
        table.align.map((a) => (a === 'right' ? 'end' : a === 'center' ? 'center' : 'start')),
        table.rows.map((row) => row.map((c) => words(c.text))),
      ])
      break
    }
    case 'space':
    case 'hr':
      break
    default:
      out.push([token.type])
  }
}

describe('reply blocks, shared with the phone', () => {
  it.each(fixtures.replies.map((r) => [r.name, r] as const))('%s', (_name, reply) => {
    const out: Block[] = []
    for (const token of marked.lexer(reply.markdown)) block(token, out)
    expect(out).toEqual(reply.blocks)
  })

  it('names the same backticked words as notes', () => {
    for (const [code, path] of fixtures.noteRefs) expect([code, noteRefFromCode(code)]).toEqual([code, path])
  })
})
