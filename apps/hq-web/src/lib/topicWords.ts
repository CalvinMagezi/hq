// Small wording helpers for topic rows: day labels, the part of a day, and the time line of a card.

import { t, tn } from '~/strings'

const sameDay = (a: Date, b: Date) => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate()

/** "Today", "Yesterday", the weekday for the last week, else the date. */
export function dayLabel(at: string, now = new Date()): string {
  const d = new Date(at)
  if (Number.isNaN(d.getTime())) return ''
  if (sameDay(d, now)) return t('topic_day_today')
  const yesterday = new Date(now)
  yesterday.setDate(now.getDate() - 1)
  if (sameDay(d, yesterday)) return t('topic_day_yesterday')
  const days = (now.getTime() - d.getTime()) / 86_400_000
  if (days < 7) return d.toLocaleDateString([], { weekday: 'long' })
  return d.toLocaleDateString([], { day: 'numeric', month: 'long' })
}

/** "Morning", "Midday", "Afternoon" or "Evening" for a time today; the short weekday for an earlier day. */
export function dayPart(at: string, now = new Date()): string {
  const d = new Date(at)
  if (Number.isNaN(d.getTime())) return ''
  if (!sameDay(d, now)) return d.toLocaleDateString([], { weekday: 'short' })
  const h = d.getHours()
  if (h < 12) return t('topic_part_morning')
  if (h < 15) return t('topic_part_midday')
  if (h < 18) return t('topic_part_afternoon')
  return t('topic_part_evening')
}

const clock = (at: string) => new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })

/** "13:05 to 14:10 · 52 messages", or "Until 14:10 · 52 messages" when the card does not know when its stretch began. */
export function stretchLine(firstAt: string | undefined, lastAt: string, count: number): string {
  const n = tn('topic_messages', count)
  if (!lastAt) return n
  return firstAt ? t('topic_stretch_range', { from: clock(firstAt), to: clock(lastAt), messages: n }) : t('topic_stretch_until', { to: clock(lastAt), messages: n })
}

/** "19 Nov": a day without the year, for a topic that settled. */
export const shortDate = (at: string | number): string => new Date(at).toLocaleDateString([], { day: 'numeric', month: 'short' })

/** "12 Nov 13:58": a day and the time, for a search hit under its #tag. */
export const shortDateTime = (at: string | number): string => `${shortDate(at)} ${new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })}`

/** "1 hour", "45 minutes", "7 days": the lifecycle times the server reports in minutes or days. */
export function minutesWords(minutes: number): string {
  if (minutes >= 1440 && minutes % 1440 === 0) return tn('topic_duration_days', minutes / 1440)
  if (minutes >= 60 && minutes % 60 === 0) return tn('topic_duration_hours', minutes / 60)
  return tn('topic_duration_minutes', minutes)
}

export const daysWords = (days: number): string => tn('topic_duration_days', days)
