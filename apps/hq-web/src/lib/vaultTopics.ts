// Topics seen from the Vault (docs/TOPICS_CONTRACT.md section 10): the switch, the chips on a note or folder, and the
// words for what can go wrong. Everything here is hidden without chat (Lite) and while Topics are off.

import { useEdition } from './edition'
import { useTopicsConfig } from '~/components/chat/useTopicsFeed'

/** Topics show in the Vault only with chat (not Lite) and with the owner's switch on, and only on a server that speaks them. */
export function useVaultTopicsOn(): boolean {
  const edition = useEdition()
  const lite = edition === 'lite'
  const { on } = useTopicsConfig(!lite)
  return on && !lite
}

/** The name a person reads for a vault folder in a line: its last part. */
export const folderName = (path: string): string => path.split('/').filter(Boolean).pop() ?? path
