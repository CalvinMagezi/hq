// The sidebar's small drawings: one stroke, drawn in the text colour, made with the DOM (never
// from markup). Each is a few path strings on a 24 by 24 grid.
export type IconName = 'chat' | 'bell' | 'notes' | 'computer' | 'plus' | 'sidebar' | 'folder' | 'branch' | 'close' | 'search' | 'right' | 'down' | 'terminal' | 'tasks' | 'globe' | 'spark'

export const ICONS: Record<IconName, string[]> = {
  chat: ['M21 15a2 2 0 0 1-2 2H8l-5 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z'],
  bell: ['M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9', 'M10.3 21a2 2 0 0 0 3.4 0'],
  notes: ['M14.5 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7.5z', 'M14 2v6h6', 'M8 13h8', 'M8 17h8'],
  computer: ['M4 4h16a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z', 'M8 21h8', 'M12 17v4'],
  plus: ['M12 5v14', 'M5 12h14'],
  sidebar: ['M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z', 'M9 3v18'],
  folder: ['M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.7-.9l-.8-1.2A2 2 0 0 0 7.9 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2z'],
  branch: ['M6 3v12', 'M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M18 9a9 9 0 0 1-9 9'],
  close: ['M18 6 6 18', 'M6 6l12 12'],
  right: ['M9 6l6 6-6 6'],
  down: ['M6 9l6 6 6-6'],
  terminal: ['M4 17l6-6-6-6', 'M12 19h8'],
  tasks: ['M9 11l3 3L22 4', 'M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11'],
  globe: ['M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z', 'M2 12h20', 'M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z'],
  // A four point star: the mark of an agent that is not Claude Code.
  spark: ['M12 3c.6 5 3 7.4 9 9-6 1.6-8.4 4-9 9-.6-5-3-7.4-9-9 6-1.6 8.4-4 9-9z'],
  search: ['M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z', 'M21 21l-4.3-4.3'],
}

const NS = 'http://www.w3.org/2000/svg'

/** A 16 pixel icon (set `size` for another), coloured by the text around it. */
export function icon(doc: Document, name: IconName, size = 16): SVGElement {
  const svg = doc.createElementNS(NS, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('width', String(size))
  svg.setAttribute('height', String(size))
  svg.setAttribute('fill', 'none')
  svg.setAttribute('stroke', 'currentColor')
  svg.setAttribute('stroke-width', '1.8')
  svg.setAttribute('stroke-linecap', 'round')
  svg.setAttribute('stroke-linejoin', 'round')
  svg.setAttribute('aria-hidden', 'true')
  svg.setAttribute('class', `ico ico-${name}`)
  for (const d of ICONS[name]) {
    const path = doc.createElementNS(NS, 'path')
    path.setAttribute('d', d)
    svg.append(path)
  }
  return svg
}
