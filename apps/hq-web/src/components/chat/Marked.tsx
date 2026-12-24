import type { SnippetPart } from '~/lib/threadSearchApi'

/** A result's words, with the ones the search matched marked. */
export function Marked({ parts }: { parts: SnippetPart[] }) {
  return (
    <span className="hq-find-text">
      {parts.map((part, i) => (
        <Part key={i} part={part} />
      ))}
    </span>
  )
}

function Part({ part }: { part: SnippetPart }) {
  const Tag = part.match ? 'mark' : 'span'
  return <Tag>{part.text}</Tag>
}
