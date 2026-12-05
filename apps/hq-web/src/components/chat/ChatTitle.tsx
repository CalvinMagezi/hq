interface Props {
  title: string
}

/** The chat's title in the head. There is one long chat, so it is only read, never renamed. */
export function ChatTitle({ title }: Props) {
  return <h2 className="a-h3">{title}</h2>
}
