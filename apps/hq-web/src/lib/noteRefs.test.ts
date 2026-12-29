import { expect, test } from 'bun:test'
import { codespanHtml, fileRefFromCode, noteRefFromCode, vaultFileLinkTarget, vaultLinkTarget, hasFilePage, vaultAnchorAttrs } from './noteRefs'

test('noteRefFromCode recognises a backticked vault path', () => {
  expect(
    noteRefFromCode('Notebooks/Projects/Example/A-Long-Note-Title-About-A-Conversion-Pipeline.md'),
  ).toBe('Notebooks/Projects/Example/A-Long-Note-Title-About-A-Conversion-Pipeline.md')
  expect(noteRefFromCode('Notebooks/Projects/My Project/Plan.md')).toBe('Notebooks/Projects/My Project/Plan.md')
  expect(noteRefFromCode('Notebooks/Inbox/PLAN.MD')).toBe('Notebooks/Inbox/PLAN.MD')
})

test('noteRefFromCode leaves ordinary inline code alone', () => {
  expect(noteRefFromCode('README.md')).toBeNull()
  expect(noteRefFromCode('cargo test --workspace')).toBeNull()
  expect(noteRefFromCode('crates/hq-web/src/lib.rs')).toBeNull()
  expect(noteRefFromCode('Notebooks/Inbox/Plan')).toBeNull()
  expect(noteRefFromCode('cat Notebooks/Inbox/Plan.md > out.md')).toBeNull()
  expect(noteRefFromCode('a/b.md\nc/d.md')).toBeNull()
  expect(noteRefFromCode(' Notebooks/Inbox/Plan.md')).toBeNull()
  expect(noteRefFromCode('')).toBeNull()
  expect(noteRefFromCode(null)).toBeNull()
})

test('noteRefFromCode refuses external and unsafe references', () => {
  expect(noteRefFromCode('https://example.com/notes/plan.md')).toBeNull()
  expect(noteRefFromCode('../secrets/plan.md')).toBeNull()
  expect(noteRefFromCode('Notebooks/../../plan.md')).toBeNull()
  expect(noteRefFromCode('/etc/notes/plan.md')).toBeNull()
  expect(noteRefFromCode(`Notebooks/${'x'.repeat(400)}.md`)).toBeNull()
})

test('vaultLinkTarget resolves vault links and relative markdown links', () => {
  expect(vaultLinkTarget('vault:Notebooks/Spec.md')).toBe('Notebooks/Spec.md')
  expect(vaultLinkTarget('note:Notebooks/Spec.md')).toBe('Notebooks/Spec.md')
  expect(vaultLinkTarget('/api/note?path=Notebooks%2FInbox%2FPlan.md')).toBe('Notebooks/Inbox/Plan.md')
  expect(vaultLinkTarget('Notebooks/Inbox/Plan.md')).toBe('Notebooks/Inbox/Plan.md')
})

test('vaultLinkTarget decodes spaces and drops a heading anchor', () => {
  expect(vaultLinkTarget('Notebooks/My%20Project/Plan.md')).toBe('Notebooks/My Project/Plan.md')
  expect(vaultLinkTarget('Notebooks/Inbox/Plan.md#risks')).toBe('Notebooks/Inbox/Plan.md')
  expect(vaultLinkTarget('vault:Notebooks/My%20Project/Plan.md#risks')).toBe('Notebooks/My Project/Plan.md')
  // A stray percent sign must not throw.
  expect(vaultLinkTarget('Notebooks/100%/Plan.md')).toBe('Notebooks/100%/Plan.md')
})

test('vaultLinkTarget ignores ordinary links', () => {
  expect(vaultLinkTarget('https://example.com/readme.md')).toBeNull()
  expect(vaultLinkTarget('https://example.com')).toBeNull()
  expect(vaultLinkTarget('#section')).toBeNull()
  expect(vaultLinkTarget('mailto:someone@example.com')).toBeNull()
  expect(vaultLinkTarget('//cdn.example.com/plan.md')).toBeNull()
  expect(vaultLinkTarget('')).toBeNull()
  expect(vaultLinkTarget(null)).toBeNull()
})

test('codespanHtml makes a vault path tappable and escapes it', () => {
  const html = codespanHtml('Notebooks/Projects/Plan.md')
  expect(html).toContain('class="md-note-ref"')
  expect(html).toContain('data-vault-note="Notebooks/Projects/Plan.md"')
  expect(html).toContain('role="button"')
  expect(html).toContain('tabindex="0"')
  expect(html).toContain('>Notebooks/Projects/Plan.md</code>')
})

test('codespanHtml keeps plain code plain and escapes markup', () => {
  expect(codespanHtml('cargo build')).toBe('<code>cargo build</code>')
  expect(codespanHtml('<script>alert("x")</script>')).toBe(
    '<code>&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;</code>',
  )
  expect(codespanHtml('a & b')).toBe('<code>a &amp; b</code>')
})

test('vaultFileLinkTarget maps a generated file link to its vault path', () => {
  expect(vaultFileLinkTarget('Exports/2026-11/Sales%20Report.xlsx')).toBe('Exports/2026-11/Sales Report.xlsx')
  expect(vaultFileLinkTarget('sandbox:/mnt/out/Exports/2026-11/dash.html')).toBe('Exports/2026-11/dash.html')
  expect(vaultFileLinkTarget('/srv/vault/Exports/2026-11/a.pdf')).toBe('Exports/2026-11/a.pdf')
  expect(vaultFileLinkTarget('/api/vault-asset?path=Exports%2Fa.xlsx')).toBe('Exports/a.xlsx')
})

test('vaultFileLinkTarget leaves real links and notes alone', () => {
  expect(vaultFileLinkTarget('https://example.com/a.xlsx')).toBeNull()
  expect(vaultFileLinkTarget('mailto:a@example.com')).toBeNull()
  expect(vaultFileLinkTarget('#section')).toBeNull()
  expect(vaultFileLinkTarget('Notebooks/Plan.md')).toBeNull()
  expect(vaultFileLinkTarget('/chat')).toBeNull()
  expect(vaultFileLinkTarget('../secret.xlsx')).toBeNull()
  expect(vaultFileLinkTarget(null)).toBeNull()
})

test('fileRefFromCode and codespanHtml turn vault file code spans into tappable file chips', () => {
  expect(fileRefFromCode('Exports/x.xlsx')).toBe('Exports/x.xlsx')
  expect(fileRefFromCode('Exports/2026-11/dash.html')).toBe('Exports/2026-11/dash.html')
  expect(fileRefFromCode('Notebooks/Report.html')).toBe('Notebooks/Report.html')
  expect(fileRefFromCode('sandbox:/mnt/out/Exports/2026-11/dash.html')).toBe('Exports/2026-11/dash.html')
  expect(fileRefFromCode('crates/hq-web/src/lib.rs')).toBeNull()
  expect(fileRefFromCode('Notebooks/Research/y.md')).toBeNull()

  const xlsx = codespanHtml('Exports/x.xlsx')
  expect(xlsx).toContain('data-vault-file="Exports/x.xlsx"')
  expect(xlsx).toContain('role="button"')
  expect(xlsx).toContain('tabindex="0"')
  expect(xlsx).toContain('>Exports/x.xlsx</code>')

  expect(codespanHtml('crates/hq-web/src/lib.rs')).toBe('<code>crates/hq-web/src/lib.rs</code>')
})

test('vaultAnchorAttrs keeps a vault: link through the sanitiser as a data attribute', () => {
  const pdf = vaultAnchorAttrs('vault:Exports/2026-12/Two%20Weeks%20%281%29.pdf')
  expect(pdf).toBe('href="/notes/Exports/2026-12/Two%20Weeks%20(1).pdf" data-vault-file="Exports/2026-12/Two Weeks (1).pdf"')
  expect(vaultAnchorAttrs('vault:Notebooks/Plan%20B.md')).toContain('data-vault-note="Notebooks/Plan B.md"')
  expect(vaultAnchorAttrs('note:Notebooks/Plan.md#goals')).toContain('data-vault-note="Notebooks/Plan.md"')
  expect(vaultAnchorAttrs('vault://Notebooks/Plan.md')).toContain('data-vault-note="Notebooks/Plan.md"')
  expect(vaultAnchorAttrs('sandbox:/mnt/out/Exports/2026-12/a.xlsx')).toContain('data-vault-file="Exports/2026-12/a.xlsx"')
})

test('vaultAnchorAttrs leaves other links alone and refuses a way out of the vault', () => {
  expect(vaultAnchorAttrs('https://example.com/a.pdf')).toBeNull()
  expect(vaultAnchorAttrs('Exports/a.pdf')).toBeNull()
  expect(vaultAnchorAttrs('javascript:alert(1)')).toBeNull()
  expect(vaultAnchorAttrs('vault:../secret.pdf')).toBeNull()
  expect(vaultAnchorAttrs('vault:%2e%2e/secret.md')).toBeNull()
  expect(vaultAnchorAttrs(null)).toBeNull()
})

test('hasFilePage says which files open in HQ', () => {
  for (const path of ['Exports/a.pdf', 'Exports/a.PNG', 'Exports/a.docx', 'Exports/a.xlsx', 'Exports/a.csv']) expect(hasFilePage(path)).toBe(true)
  for (const path of ['Exports/a.zip', 'Exports/a.apk', 'Exports/a']) expect(hasFilePage(path)).toBe(false)
})
