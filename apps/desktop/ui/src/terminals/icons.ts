// The HQ icon pack, drawn on a 24 by 24 grid with 2 px rounded bars that stop short of each other, the way
// the pyramid mark is built. Each stroke belongs to the upper part (`u`, blue when two-tone) or the lower
// part (`l`, green). Drawn with the DOM, never from markup. Two-tone marks only the room the person is in.
export type IconPart = 'u' | 'l'
export type IconName =
  | 'approve'
  | 'back'
  | 'branch'
  | 'building'
  | 'chat'
  | 'clock'
  | 'close'
  | 'command'
  | 'computer'
  | 'copy'
  | 'decline'
  | 'delete'
  | 'desk'
  | 'done'
  | 'down'
  | 'find'
  | 'floor'
  | 'folder'
  | 'globe'
  | 'hq'
  | 'keys'
  | 'link'
  | 'lock'
  | 'log'
  | 'map'
  | 'model'
  | 'mods'
  | 'more'
  | 'note'
  | 'notice'
  | 'offline'
  | 'ops'
  | 'pair'
  | 'phone'
  | 'plus'
  | 'publish'
  | 'push'
  | 'quiet'
  | 'restart'
  | 'right'
  | 'rules'
  | 'send'
  | 'shift'
  | 'sidebar'
  | 'sound'
  | 'spend'
  | 'split'
  | 'staff'
  | 'start'
  | 'stepin'
  | 'stepout'
  | 'stop'
  | 'task'
  | 'terminal'
  | 'testlab'
  | 'update'
  | 'vault'
  | 'waiting'
  | 'warning'
  | 'wing'
  | 'working'

export const ICONS: Record<IconName, Array<[string, IconPart]>> = {
  approve: [['M4.5 12.5L8.8 16.8', 'l'], ['M11 14.6L19.5 6', 'u']],
  back: [['M15 5L8.5 11.2', 'u'], ['M8.5 12.8L15 19', 'l']],
  branch: [['M5 5a2 2 0 1 0 4 0a2 2 0 1 0 -4 0', 'u'], ['M5 19a2 2 0 1 0 4 0a2 2 0 1 0 -4 0', 'l'], ['M15 7a2 2 0 1 0 4 0a2 2 0 1 0 -4 0', 'u'], ['M7 8L7 16', 'l'], ['M17 10c0 4-6 3-9 7.5', 'l']],
  building: [['M4 10L10.5 4.8', 'u'], ['M13.5 4.8L20 10', 'u'], ['M6 13.5L6 20', 'l'], ['M18 13.5L18 20', 'l'], ['M10 20L14 20', 'l'], ['M10.5 13L13.5 13', 'l']],
  chat: [['M5 5L19 5', 'u'], ['M3 8L3 14', 'u'], ['M21 8L21 14', 'l'], ['M6 17L15 17', 'l'], ['M6 17L4 21', 'l']],
  clock: [['M12 4a8 8 0 0 1 8 8', 'u'], ['M20 12a8 8 0 0 1-16 0a8 8 0 0 1 8-8', 'l'], ['M12 8L12 12', 'u'], ['M12 12L15 14', 'l']],
  close: [['M6 6L10.5 10.5', 'u'], ['M13.5 13.5L18 18', 'u'], ['M18 6L13.5 10.5', 'l'], ['M10.5 13.5L6 18', 'l']],
  command: [['M5 10.5a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0 -11 0', 'u'], ['M15.5 15.5L20 20', 'l']],
  computer: [['M4 5L20 5', 'u'], ['M3 8L3 14', 'l'], ['M21 8L21 14', 'l'], ['M6 17L18 17', 'l'], ['M9 21L15 21', 'l']],
  copy: [['M9 3L19 3', 'u'], ['M21 5L21 15', 'u'], ['M3 9L3 19', 'l'], ['M5 21L15 21', 'l'], ['M17 9L17 17', 'l'], ['M7 7L15 7', 'l']],
  decline: [['M5 5L10.5 10.5', 'u'], ['M13.5 13.5L19 19', 'l'], ['M19 5L5 19', 'l']],
  delete: [['M4 6L20 6', 'u'], ['M9 3L15 3', 'u'], ['M6.5 9L7.5 20', 'l'], ['M17.5 9L16.5 20', 'l'], ['M10 21L14 21', 'l']],
  desk: [['M4.5 7L11 3.5', 'u'], ['M13 3.5L19.5 7', 'u'], ['M7 8.8L12 11.4', 'u'], ['M12 11.4L17 8.8', 'u'], ['M4.5 9.8L4.5 16', 'l'], ['M19.5 9.8L19.5 16', 'l'], ['M6.5 18L11 20.5', 'l'], ['M13 20.5L17.5 18', 'l'], ['M12 13.6L12 18.4', 'l']],
  done: [['M4.5 12.5L8.8 16.8', 'l'], ['M11 14.6L19.5 6', 'l']],
  down: [['M6 9L10.6 13.4', 'u'], ['M13.4 13.4L18 9', 'l']],
  find: [['M5 10.5a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0 -11 0', 'u'], ['M15.5 15.5L20 20', 'l'], ['M8 10.5L13 10.5', 'l']],
  floor: [['M8 5L16 5', 'u'], ['M6 12L18 12', 'l'], ['M4 19L20 19', 'l']],
  folder: [['M3 5L9 5', 'u'], ['M11 7L21 7', 'u'], ['M3 9L3 19', 'l'], ['M21 10L21 19', 'l'], ['M6 21L18 21', 'l']],
  globe: [['M4 12a8 8 0 1 0 16 0a8 8 0 1 0 -16 0', 'u'], ['M4 12L20 12', 'l'], ['M12 4c3 3 3 13 0 16', 'l']],
  hq: [['M3.5 17.5L8.5 3.6', 'u'], ['M10 4.8L12 12.2', 'u'], ['M11.6 3L20 10.2', 'u'], ['M14 12.3L20 13', 'u'], ['M6 19L11 15.4', 'l'], ['M13 15.4L19.5 16.1', 'l'], ['M6.5 21.3L12.4 22', 'l'], ['M14.4 21.6L19.5 17.9', 'l']],
  keys: [['M4 9a4 4 0 1 0 8 0a4 4 0 1 0 -8 0', 'u'], ['M11 12.5L18.5 20', 'l'], ['M16 17.5L18 15.5', 'l']],
  link: [['M10 14L14 10', 'u'], ['M8.5 11.5L6 14a3.5 3.5 0 0 0 5 5l2.5-2.5', 'l'], ['M15.5 12.5L18 10a3.5 3.5 0 0 0-5-5l-2.5 2.5', 'u']],
  lock: [['M8 10L8 7', 'u'], ['M8 7a4 4 0 0 1 8 0v3', 'u'], ['M5 13L5 19', 'l'], ['M19 13L19 19', 'l'], ['M8 21L16 21', 'l'], ['M12 15L12 17', 'l']],
  log: [['M5 6L19 6', 'u'], ['M5 10L15 10', 'u'], ['M5 14L19 14', 'l'], ['M5 18L12 18', 'l']],
  map: [['M4 8L11 4.5', 'u'], ['M13 4.5L20 8', 'u'], ['M4 12.5L11 16', 'l'], ['M13 16L20 12.5', 'l'], ['M4 17L11 20.5', 'l'], ['M13 20.5L20 17', 'l']],
  model: [['M8 4L16 4', 'u'], ['M20 8L20 16', 'u'], ['M4 8L4 16', 'l'], ['M8 20L16 20', 'l'], ['M10 10L14 10', 'u'], ['M10 14L14 14', 'l']],
  mods: [['M4 4L10 4', 'u'], ['M4 7L4 10', 'u'], ['M14 4L20 4', 'l'], ['M20 7L20 10', 'l'], ['M4 14L4 20', 'l'], ['M7 20L10 20', 'l'], ['M14 14L20 20', 'l']],
  more: [['M3.8 12a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0', 'u'], ['M10.8 12a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0', 'u'], ['M17.8 12a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0', 'l']],
  note: [['M6 4L14 4', 'u'], ['M18 8L18 20', 'l'], ['M6 7L6 20', 'u'], ['M9 20L15 20', 'l'], ['M14 4L18 8', 'u']],
  notice: [['M6 16V11a6 6 0 0 1 12 0v5', 'u'], ['M4 18L20 18', 'l'], ['M10.5 21L13.5 21', 'l']],
  offline: [['M4 12a8 8 0 1 0 16 0a8 8 0 1 0 -16 0', 'u'], ['M6 18L18 6', 'l']],
  ops: [['M6 4L6 13', 'u'], ['M12 4L12 9', 'u'], ['M18 4L18 19', 'l'], ['M6 16.5L6 19', 'l'], ['M12 12.5L12 19', 'l']],
  pair: [['M4 12a5 5 0 1 0 10 0a5 5 0 1 0 -10 0', 'u'], ['M10 12a5 5 0 1 0 10 0a5 5 0 1 0 -10 0', 'l']],
  phone: [['M9 3L15 3', 'u'], ['M7 6L7 18', 'l'], ['M17 6L17 18', 'l'], ['M10 21L14 21', 'l']],
  plus: [['M12 4L12 10', 'u'], ['M12 14L12 20', 'l'], ['M4 12L10 12', 'u'], ['M14 12L20 12', 'l']],
  publish: [['M12 15L12 4', 'u'], ['M8 8L11 5', 'u'], ['M13 5L16 8', 'u'], ['M4 13L4 19', 'l'], ['M20 13L20 19', 'l'], ['M7 21L17 21', 'l']],
  push: [['M12 20L12 9', 'l'], ['M7 9L11 5', 'u'], ['M13 5L17 9', 'u'], ['M5 3L19 3', 'u']],
  quiet: [['M4 12L6 12', 'u'], ['M9 12L11 12', 'u'], ['M14 12L16 12', 'l'], ['M19 12L20 12', 'l']],
  restart: [['M20 12a8 8 0 0 1-13.7 5.6', 'l'], ['M4 12a8 8 0 0 1 13.7-5.6', 'u'], ['M17.7 3L17.7 6.6', 'u'], ['M17.7 6.6L14 6.6', 'u'], ['M6.3 21L6.3 17.4', 'l']],
  right: [['M9 6L13.4 10.6', 'u'], ['M13.4 13.4L9 18', 'l']],
  rules: [['M5 6L10.5 3.6', 'u'], ['M13.5 3.6L19 6', 'u'], ['M5 9.5L5 12.5', 'l'], ['M19 9.5L19 12.5', 'l'], ['M6.5 16L11 20.4', 'l'], ['M13 20.4L17.5 16', 'l']],
  send: [['M4 12L14 12', 'l'], ['M13 6L19 12', 'u'], ['M19 12L13 18', 'l']],
  shift: [['M4 5L14 5', 'u'], ['M4 10L10 10', 'u'], ['M4 15L10 15', 'l'], ['M4 20L14 20', 'l'], ['M15 10l3 2.5-3 2.5', 'l'], ['M18 12.5L21 12.5', 'l']],
  sidebar: [['M4 4L20 4', 'u'], ['M4 20L20 20', 'l'], ['M4 7L4 17', 'u'], ['M20 7L20 17', 'l'], ['M9.5 7L9.5 17', 'l']],
  sound: [['M4 9L4 15', 'u'], ['M7 7L11 4', 'u'], ['M7 17L11 20', 'u'], ['M14 9L14 15', 'l'], ['M17.5 7L17.5 17', 'l'], ['M21 10L21 14', 'l']],
  spend: [['M12 4a8 8 0 0 1 8 8', 'u'], ['M20 12a8 8 0 0 1-16 0a8 8 0 0 1 8-8', 'l'], ['M10 9L14 9', 'u'], ['M10 15L14 15', 'l'], ['M12 7L12 17', 'l']],
  split: [['M4 4L10 4', 'u'], ['M4 7L4 17', 'u'], ['M4 20L10 20', 'u'], ['M14 4L20 4', 'l'], ['M20 7L20 17', 'l'], ['M14 20L20 20', 'l'], ['M12 7L12 17', 'l']],
  staff: [['M9 7a3 3 0 1 0 6 0a3 3 0 1 0 -6 0', 'u'], ['M5 20L8.5 14.5', 'l'], ['M19 20L15.5 14.5', 'l'], ['M10.5 13L13.5 13', 'l']],
  start: [['M7 4L7 20', 'l'], ['M9.5 5L18.5 10.5', 'u'], ['M18.5 13.5L9.5 19', 'l']],
  stepin: [['M3 12L12 12', 'l'], ['M9 8L13 12', 'l'], ['M13 12L9 16', 'l'], ['M17 4L20 4', 'u'], ['M20 7L20 17', 'u'], ['M17 20L20 20', 'u']],
  stepout: [['M9 12L20 12', 'l'], ['M17 8L21 12', 'l'], ['M21 12L17 16', 'l'], ['M4 4L7 4', 'u'], ['M4 7L4 17', 'u'], ['M4 20L7 20', 'u']],
  stop: [['M7 5L17 5', 'u'], ['M19 7L19 17', 'u'], ['M5 7L5 17', 'l'], ['M7 19L17 19', 'l']],
  task: [['M4.5 7L6.5 9', 'u'], ['M6.5 9L9.5 5', 'u'], ['M12 7L20 7', 'u'], ['M4.5 15L6.5 17', 'l'], ['M6.5 17L9.5 13', 'l'], ['M12 15L20 15', 'l']],
  terminal: [['M5 7L9.5 11.5', 'u'], ['M9.5 12.5L5 17', 'u'], ['M12.5 17L19 17', 'l']],
  testlab: [['M9 3L15 3', 'u'], ['M10 6L10 10', 'u'], ['M14 6L14 10', 'u'], ['M10 13L5.5 20', 'l'], ['M14 13L18.5 20', 'l'], ['M8.5 21L15.5 21', 'l']],
  update: [['M12 4L12 14', 'u'], ['M8 10L11 13', 'u'], ['M13 13L16 10', 'u'], ['M4 17L4 20', 'l'], ['M20 17L20 20', 'l'], ['M7 21L17 21', 'l']],
  vault: [['M6 4L15 4', 'u'], ['M18 7L18 20', 'u'], ['M6 7L6 20', 'l'], ['M9 20L15 20', 'l'], ['M9.5 10L14.5 10', 'l'], ['M9.5 14L13 14', 'l']],
  waiting: [['M6 3L18 3', 'u'], ['M7 6L11 11', 'u'], ['M17 6L13 11', 'u'], ['M11 13L7 18', 'l'], ['M13 13L17 18', 'l'], ['M6 21L18 21', 'l']],
  warning: [['M10.6 4.5L4 17', 'u'], ['M13.4 4.5L20 17', 'u'], ['M6.5 20L17.5 20', 'l'], ['M12 9L12 13', 'l'], ['M11.6 16.5a0.4 0.4 0 1 0 0.8 0a0.4 0.4 0 1 0 -0.8 0', 'l']],
  wing: [['M9 3L15 3', 'u'], ['M7 6L7 18', 'l'], ['M17 6L17 18', 'l'], ['M10 21L14 21', 'l']],
  working: [['M5 19L5 14', 'u'], ['M10 19L10 10', 'u'], ['M15 19L15 6', 'l'], ['M20 19L20 3', 'l']],
}

const NS = 'http://www.w3.org/2000/svg'

/** A 16 pixel icon (set `size` for another), coloured by the text around it, or blue over green when `duo`. */
export function icon(doc: Document, name: IconName, size = 16, duo = false): SVGElement {
  const svg = doc.createElementNS(NS, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('width', String(size))
  svg.setAttribute('height', String(size))
  svg.setAttribute('fill', 'none')
  svg.setAttribute('stroke', 'currentColor')
  svg.setAttribute('stroke-width', '2')
  svg.setAttribute('stroke-linecap', 'round')
  svg.setAttribute('stroke-linejoin', 'round')
  svg.setAttribute('aria-hidden', 'true')
  svg.setAttribute('class', duo ? `ico ico-${name} duo` : `ico ico-${name}`)
  for (const [d, part] of ICONS[name]) {
    const path = doc.createElementNS(NS, 'path')
    path.setAttribute('d', d)
    path.setAttribute('class', part)
    svg.append(path)
  }
  return svg
}
