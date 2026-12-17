// The page asks `/api/hello` from its head, before any script has downloaded. Every other start-up
// read waits for the answer (the saved copy is named with the HQ's id, lib/savedCopy.ts), so on a
// slow link, such as the HQ window reaching a phone, that one round trip used to start only after
// the scripts had arrived and run. Started here, it travels while they do.
export const EARLY_HELLO_KEY = '__hqHello'
/** The same request, for the one reader that only wants the headers (lib/hubWindow.ts). */
export const EARLY_HELLO_HEADERS_KEY = '__hqHelloHeaders'

/** Runs in the head. The first `fetchHello` takes the answer; nothing else reads it. */
export const EARLY_HELLO_SCRIPT = `try{window.${EARLY_HELLO_KEY}=window.${EARLY_HELLO_HEADERS_KEY}=fetch('/api/hello',{cache:'no-store'})}catch(e){}`

/** The head's request, once. Null when there was none (a prerender, a test) or it was already taken. */
export function takeEarlyHello(): Promise<Response> | null {
  if (typeof window === 'undefined') return null
  const w = window as unknown as Record<string, Promise<Response> | undefined>
  const early = w[EARLY_HELLO_KEY]
  w[EARLY_HELLO_KEY] = undefined
  // A copy: the other reader may have its own, and a body can be read once.
  return early ? early.then((res) => res.clone()) : null
}

/** The head's request for a reader that wants only the headers, once. Its own copy, so it never uses up the body `takeEarlyHello` reads. */
export function takeEarlyHelloHeaders(): Promise<Response> | null {
  if (typeof window === 'undefined') return null
  const w = window as unknown as Record<string, Promise<Response> | undefined>
  const early = w[EARLY_HELLO_HEADERS_KEY]
  w[EARLY_HELLO_HEADERS_KEY] = undefined
  return early ? early.then((res) => res.clone()) : null
}
