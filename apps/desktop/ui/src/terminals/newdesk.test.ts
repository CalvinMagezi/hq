import { describe, expect, test } from 'bun:test'
import { BRANCH_MAX_LEN, branchFromJob, validateBranchName, validateDeskDraft } from './newdesk'

describe('branchFromJob', () => {
  test('builds an hq/ kebab branch from the first words', () => {
    expect(branchFromJob('Make the login page keep the next value')).toBe('hq/make-the-login-page-keep-the-next')
    expect(branchFromJob('Fix login bug!')).toBe('hq/fix-login-bug')
  })

  test('returns empty string when job has no alphanumeric words', () => {
    expect(branchFromJob('')).toBe('')
    expect(branchFromJob('   --- !!!  ')).toBe('')
  })

  test('caps length at 40 characters without trailing dash', () => {
    const branch = branchFromJob('Refactor authentication middleware across every workspace service and endpoint')
    expect(branch.startsWith('hq/')).toBe(true)
    expect(branch.length).toBeLessThanOrEqual(BRANCH_MAX_LEN)
    expect(branch.endsWith('-')).toBe(false)
  })

  test('truncates a single very long word cleanly', () => {
    const branch = branchFromJob('supercalifragilisticexpialidociousmorewordshere')
    expect(branch.length).toBe(BRANCH_MAX_LEN)
    expect(branch.startsWith('hq/supercalifragilistic')).toBe(true)
  })
})

describe('validateBranchName', () => {
  test('accepts valid branch names', () => {
    for (const ok of ['hq/fix-login', 'feat/add_desk', 'release/1.4']) {
      expect(validateBranchName(ok)).toBeNull()
    }
  })

  test('rejects unsafe or invalid branch names', () => {
    for (const bad of ['', '-dash', 'a..b', 'with space', 'bad~1', 'bad^2', 'bad:ref', 'bad?x', 'bad*x', 'bad[0]', 'bad\\x', 'foo.lock']) {
      expect(validateBranchName(bad)).not.toBeNull()
    }
  })
})

describe('validateDeskDraft', () => {
  test('requires agent, job, and valid branch', () => {
    expect(validateDeskDraft({ agent: '', job: 'Fix login', branch: 'hq/fix-login' })).not.toBeNull()
    expect(validateDeskDraft({ agent: 'claude-code', job: '   ', branch: 'hq/fix-login' })).not.toBeNull()
    expect(validateDeskDraft({ agent: 'claude-code', job: 'Fix login', branch: '-bad' })).not.toBeNull()
    expect(validateDeskDraft({ agent: 'claude-code', job: 'Fix login', branch: 'hq/fix-login' })).toBeNull()
  })
})
