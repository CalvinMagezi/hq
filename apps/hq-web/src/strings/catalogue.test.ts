import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { ANDROID_OUT, ANDROID_STEPS_OUT, androidFile, androidStepsFile, load, placeholders, WEB_OUT, webFile, webKeys } from '../../../../scripts/strings/build'
import { t, tn } from '.'
import { androidInlineStrings, desktopInlineStrings, inlineCounts, inlineStrings } from '../../../../scripts/strings/inline'
import baseline from './inline-baseline.json'

/** Reading every web source to pick the web's keys takes a few seconds on a busy machine. */
const SOURCE_SCAN_MS = 30_000

describe('the catalogue', () => {
  const cat = load()

  test('the generated web and phone files are current', () => {
    expect(readFileSync(WEB_OUT, 'utf8')).toBe(webFile(webKeys(cat)))
    expect(readFileSync(ANDROID_OUT, 'utf8')).toBe(androidFile(cat))
    expect(readFileSync(ANDROID_STEPS_OUT, 'utf8')).toBe(androidStepsFile(cat))
  }, SOURCE_SCAN_MS)

  test("the web file leaves the phone's own sentences out, and keeps keys the code builds", () => {
    const code = "t('settings_title') + t(`note_export_${kind}`)"
    const kept = Object.keys(webKeys({ settings_title: 'Settings', note_export_pdf: 'PDF', voice_mic_needed: 'x' }, code))
    expect(kept).toEqual(['settings_title', 'note_export_pdf'])
  })

  test('every plural form uses the same names', () => {
    for (const [key, v] of Object.entries(cat)) {
      if (typeof v === 'string') continue
      const names = Object.values(v).map((s) => placeholders(s).sort().join(','))
      expect(new Set(names).size, key).toBe(1)
    }
  })

  test('a name the apps would print as it stands is refused', () => {
    expect(() => load('tz: "HQ is in {hqCity}"')).toThrow('never filled in')
    expect(() => load('left:\n  other: "{nLeft} left"')).toThrow('never filled in')
    expect(load('tz: "HQ is in {hq_city}"')).toEqual({ tz: 'HQ is in {hq_city}' })
  })

  test('no sentence uses an em dash', () => {
    for (const [key, v] of Object.entries(cat)) expect(JSON.stringify(v).includes('—'), key).toBe(false)
  })

  test('t and tn fill names and pick the plural form', () => {
    expect(t('state_starting', { seconds: 12 })).toBe('Starting HQ · 12 s')
    expect(tn('updates_cleared', 1)).toBe('1 update cleared')
    expect(tn('updates_cleared', 4)).toBe('4 updates cleared')
  })
})

describe('inline strings (N20, in all three apps)', () => {
  test('finds text a person reads', () => {
    expect(inlineStrings('<p>Hello there</p><input placeholder="Search notes" />')).toEqual(['Hello there', 'Search notes'])
    expect(inlineStrings('<p>{t("state_offline")}</p>')).toEqual([])
    expect(inlineStrings('`<button aria-label="${escapeHtml(t(\'chat_table_copy\'))}">`')).toEqual([])
    expect(inlineStrings('`<button aria-label="Copy ${name}">`')).toEqual(['Copy ${name}'])
  })

  test('finds text the Mac windows write in code', () => {
    expect(desktopInlineStrings("el.textContent = 'Copy'\nfoot.textContent = `${n} waiting for you`")).toEqual(['Copy', '${n} waiting for you'])
    expect(desktopInlineStrings("h(doc, 'div', 'row on', t('term_close'))\n// a comment about some words")).toEqual([])
  })

  test('finds text the phone writes in code', () => {
    expect(androidInlineStrings('Text("Hello there")\nModifier.semantics { contentDescription = "Close it" }')).toEqual(['Hello there', 'Close it'])
    expect(androidInlineStrings('Text("${past.size}")\nText("\\u2022 $line")\nText(stringResource(R.string.close))')).toEqual([])
  })

  test('no file has more inline strings than it had when the catalogue arrived', () => {
    const was = baseline as Record<string, number>
    const grown = Object.entries(inlineCounts())
      .filter(([file, n]) => n > (was[file] ?? 0))
      .map(([file, n]) => `${file}: ${n} (was ${was[file] ?? 0}); take the words from apps/strings/en.yaml`)
    expect(grown).toEqual([])
  })
})
