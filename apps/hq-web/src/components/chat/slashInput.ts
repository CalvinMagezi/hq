/** A message that starts with a slash. There are no slash commands, but a lone `/word` is told so instead of being sent. */
export function isSlashInput(val: string): boolean {
  return val.trimStart().startsWith('/')
}

export function parseSlashCommand(input: string): { command: string; args: string | null } | null {
  const trimmed = input.trim()
  if (!trimmed.startsWith('/')) return null
  const spaceIdx = trimmed.indexOf(' ')
  if (spaceIdx === -1) {
    return { command: trimmed.toLowerCase(), args: null }
  }
  const command = trimmed.slice(0, spaceIdx).toLowerCase()
  const args = trimmed.slice(spaceIdx + 1).trim()
  return { command, args: args.length > 0 ? args : null }
}
