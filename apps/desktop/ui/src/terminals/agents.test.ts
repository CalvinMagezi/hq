import { describe, expect, test } from 'bun:test'
import { agentLook, needWords } from './agents'

describe('agent marks', () => {
  test('every spelling the host uses lands on one agent', () => {
    const table: Array<[string | null | undefined, string]> = [
      ['claude', 'Claude Code'],
      ['claude-code', 'Claude Code'],
      ['codex', 'Codex'],
      ['antigravity', 'Antigravity'],
      ['agy', 'Antigravity'],
      ['AGY', 'Antigravity'],
      ['cursor', 'Cursor'],
      ['cursor-agent', 'Cursor'],
      ['copilot', 'Copilot'],
      ['github-copilot', 'Copilot'],
      ['opencode', 'OpenCode'],
      ['gemini', 'Gemini CLI'],
      ['pi', 'Pi'],
      ['hermes', 'Hermes'],
      ['aider', 'Aider'],
    ]
    for (const [kind, name] of table) expect(agentLook(kind).name, String(kind)).toBe(name)
  })

  test('only Claude gets the Claude colour', () => {
    const claude = agentLook('claude').color
    for (const kind of ['codex', 'agy', 'cursor', 'copilot', 'opencode', 'gemini', 'pi', 'hermes', 'aider', 'kimi', 'qwen']) {
      expect(agentLook(kind).color, kind).not.toBe(claude)
    }
  })

  test('each known agent has its own letter and name', () => {
    const kinds = ['claude', 'codex', 'agy', 'cursor', 'copilot', 'opencode', 'gemini', 'pi', 'hermes', 'aider', 'kimi', 'qwen']
    expect(new Set(kinds.map((k) => agentLook(k).name)).size).toBe(kinds.length)
    expect(new Set(kinds.map((k) => agentLook(k).letter)).size).toBe(kinds.length)
  })

  test('a missing or new kind is neutral, and says its own name', () => {
    expect(agentLook(null).letter).toBe('·')
    expect(agentLook('').name).toBe('Agent')
    const odd = agentLook('Zed-Agent')
    expect(odd.name).toBe('Zed-agent')
    expect(odd.color).toBe(agentLook(null).color)
  })

  test('state words never call an unread agent idle', () => {
    expect(needWords('unknown')).toContain('not read')
    expect(needWords('idle')).toBe('idle')
    expect(needWords('blocked')).toBe('needs you')
  })
})
