import { useState } from 'react'

/** What is typed for each helper and not sent. In memory only: a reload starts clean. */
const typed = new Map<string, string>()

export function clearHelperWords() {
  typed.clear()
}

export function setHelperWords(id: string, text: string) {
  if (text) typed.set(id, text)
  else typed.delete(id)
}

export const helperWords = (id: string) => typed.get(id) ?? ''

/**
 * The words in a helper's message box. The box goes away when the helper asks something, stops or loses its computer,
 * all of which can happen mid-sentence, so the words outlive it.
 */
export function useHelperWords(id: string): [string, (text: string) => void] {
  const [text, setText] = useState(() => helperWords(id))
  return [
    text,
    (next) => {
      setHelperWords(id, next)
      setText(next)
    },
  ]
}
