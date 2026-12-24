import { useSyncExternalStore } from 'react'

const never = () => () => {}

/**
 * False on the server and while the page shell hydrates, true from then on. The shell is made once, for the
 * home address, and shipped as the first paint of every page. What the first render draws from another
 * address must match it: different elements make React throw the page away and draw it again (error 418),
 * and a different class or attribute is never corrected at all.
 */
export function useHydrated(): boolean {
  return useSyncExternalStore(never, () => true, () => false)
}
