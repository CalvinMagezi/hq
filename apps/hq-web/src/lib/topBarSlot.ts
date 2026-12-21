import { createContext, useContext } from 'react'

/** DOM slot inside `.a-top-actions` where Chat portals its narrow-screen header actions so narrow viewports keep one header. */
export const TopBarSlotContext = createContext<HTMLElement | null>(null)

export function useTopBarSlot(): HTMLElement | null {
  return useContext(TopBarSlotContext)
}
