/** One element with its class, text and attributes. Text goes in as text, never as markup. */
export function el<K extends keyof HTMLElementTagNameMap>(doc: Document, tag: K, className = '', text = '', attrs: Record<string, string> = {}): HTMLElementTagNameMap[K] {
  const node = doc.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value)
  return node
}
