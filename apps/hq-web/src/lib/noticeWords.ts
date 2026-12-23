import { t } from '~/strings'
import { computerInSentence } from './names'

const SCREEN = /-{5} session output -{5}\n([\s\S]*?)\n-{5} end session output -{5}/
const FROM_HELPER = /^Session \S+ on (\S+) (?=\w)/
const SENTENCE_ENDS = /(?<=[.:])[ \t]+/
const TOOL = /`harness_session_\w+`/
/** Sentences for an agent, not a person: a tool to call, the session's id, its resume token. */
const FOR_AGENTS = [TOOL, /^Session `\S+` \(\S+\) exited\.$/, /^Resume token /]

/**
 * A notice about a helper in words for a person. HQ writes one text for the owner and for agents, so it names a
 * session id and the tools an agent would call; here the page's own buttons do those things. `short` leaves out the
 * quoted screen, for a row or a card. Other notices pass through unchanged.
 */
export function noticeWords(text: string, short = false): string {
  if (!TOOL.test(text)) return text
  const at = SCREEN.exec(text)
  const before = forPerson(at ? text.slice(0, at.index) : text)
  const after = at ? forPerson(text.slice(at.index + at[0].length)) : ''
  if (!short) return [before, at?.[1], after].filter(Boolean).join('\n\n')
  return [before.replace(/^Final output:$/, '').replace(/:$/, '.'), after].filter(Boolean).join(' ').replace(/\s+/g, ' ')
}

function forPerson(text: string): string {
  return text
    .replace(FROM_HELPER, (_, host: string) => `${t('notice_from_helper', { computer: computerInSentence(host) })} `)
    .replace('then resume it with `harness_session_resume`', t('notice_then_continue'))
    .split('\n')
    .map((line) => {
      const sentences = line.split(SENTENCE_ENDS)
      const kept = sentences.filter((s) => !FOR_AGENTS.some((p) => p.test(s)))
      return kept.length === sentences.length ? line : kept.join(' ')
    })
    .join('\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
}
