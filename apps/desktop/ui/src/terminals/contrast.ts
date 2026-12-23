// How well one colour reads on another (WCAG), for the window's own colours and a mod's.

export function rgb(hex: string): [number, number, number] {
  const n = Number.parseInt(hex.slice(1), 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

function luminance(hex: string): number {
  const [r, g, b] = rgb(hex).map((c) => {
    const v = c / 255
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** 1 (the same colour) to 21 (black on white). */
export function ratio(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
}

/** `a` moved toward `b` by `t` (0 is `a`, 1 is `b`), as `#rrggbb`. */
export function mix(a: string, b: string, t: number): string {
  const [x, y] = [rgb(a), rgb(b)]
  return '#' + x.map((c, i) => Math.round(c + (y[i] - c) * t).toString(16).padStart(2, '0')).join('')
}

/** `color`, moved toward `ink` only as far as it takes to read at `min` on every surface. */
export function legible(color: string, ink: string, surfaces: string[], min = 4.5): string {
  for (let t = 0; t < 1; t += 0.05) {
    const c = mix(color, ink, t)
    if (surfaces.every((s) => ratio(c, s) >= min)) return c
  }
  return ink
}
