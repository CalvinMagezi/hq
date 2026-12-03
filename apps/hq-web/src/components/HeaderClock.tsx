import { useEffect, useState } from 'react'
import { clockLine, deviceTimeZone, useClockZone } from '~/lib/clock'
import { t } from '~/strings'

const TICK_MS = 15_000

/**
 * The time, the day and the city in the top bar, in the zone the person chose in Settings (the device's zone until
 * they choose). From 1024 px it shows all three, from 768 px the time alone, and a phone none of it. It draws
 * nothing until the browser has the time, so the prerendered page and the first client render agree.
 */
export function HeaderClock() {
  const pinned = useClockZone()
  const [now, setNow] = useState<Date | null>(null)
  useEffect(() => {
    setNow(new Date())
    const id = window.setInterval(() => setNow(new Date()), TICK_MS)
    return () => window.clearInterval(id)
  }, [])
  if (!now) return null
  const line = clockLine(now, pinned || deviceTimeZone())
  return (
    <span className="a-clock" aria-label={t('clock_aria', { city: line.city })}>
      <b>{line.time}</b>
      <span className="a-clock-day">{`${line.day} · ${line.city}`}</span>
    </span>
  )
}
