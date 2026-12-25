import { Fragment } from 'react'

const ADDRESS = /\bhttps?:\/\/[^\s<>"'`]+/g

/** Punctuation that ends a sentence, not an address. A closing bracket stays when the address opened it. */
function trimEnd(url: string): string {
  let out = url
  for (;;) {
    const last = out[out.length - 1]
    if ('.,;:!?*_'.includes(last)) out = out.slice(0, -1)
    else if ((last === ')' && !out.includes('(')) || (last === ']' && !out.includes('[')) || (last === '}' && !out.includes('{'))) out = out.slice(0, -1)
    else return out
  }
}

/** Plain words as typed, with the web addresses in them made into links. */
export function Linked({ text }: { text: string }) {
  const parts: React.ReactNode[] = []
  let done = 0
  for (const found of text.matchAll(ADDRESS)) {
    const url = trimEnd(found[0])
    if (url.endsWith('//')) continue
    parts.push(
      <Fragment key={found.index}>
        {text.slice(done, found.index)}
        <a className="hq-msg-link" href={url} target="_blank" rel="noopener noreferrer">
          {url}
        </a>
      </Fragment>,
    )
    done = found.index + url.length
  }
  parts.push(text.slice(done))
  return <>{parts}</>
}
