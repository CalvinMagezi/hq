/**
 * The topic left open in the Topics place, so the next tap on Topics from somewhere else opens it again, as on the
 * phone. Back to the list, or a tap on Topics while in it, leaves it for good. Memory only: a reload starts at the list.
 */
let last: string | null = null

export const lastTopic = () => last

export function rememberTopic(id: string | null) {
  last = id
}
