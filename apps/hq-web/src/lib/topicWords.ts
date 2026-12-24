// Small wording helpers for topic rows: day labels, the part of a day, and the time line of a card.

import { t, tn } from '~/strings'
import { clockTime, daysAgo, hourOf, longDay, weekday } from './time'

/** "Today", "Yesterday", the weekday for the last week, else the date. */
export function dayLabel(at: string, now = new Date()): string {
  const d = new Date(at)
  if (Number.isNaN(d.getTime())) return ''
  const days = daysAgo(d, now.getTime())
  if (days <= 0) return t('topic_day_today')
  if (days === 1) return t('topic_day_yesterday')
  return days < 7 ? weekday(d, 'long') : longDay(d)
}

/** "Morning", "Midday", "Afternoon" or "Evening" for a time today; the short weekday for an earlier day. */
export function dayPart(at: string, now = new Date()): string {
  const d = new Date(at)
  if (Number.isNaN(d.getTime())) return ''
  if (daysAgo(d, now.getTime()) !== 0) return weekday(d)
  const h = hourOf(d)
  if (h < 12) return t('topic_part_morning')
  if (h < 15) return t('topic_part_midday')
  if (h < 18) return t('topic_part_afternoon')
  return t('topic_part_evening')
}

/** "13:05 to 14:10 · 52 messages", or "Until 14:10 · 52 messages" when the card does not know when its stretch began. */
export function stretchLine(firstAt: string | undefined, lastAt: string, count: number): string {
  const n = tn('topic_messages', count)
  if (!lastAt) return n
  return firstAt ? t('topic_stretch_range', { from: clockTime(firstAt), to: clockTime(lastAt), messages: n }) : t('topic_stretch_until', { to: clockTime(lastAt), messages: n })
}

/** "1 hour", "45 minutes", "7 days": the lifecycle times the server reports in minutes or days. */
export function minutesWords(minutes: number): string {
  if (minutes >= 1440 && minutes % 1440 === 0) return tn('topic_duration_days', minutes / 1440)
  if (minutes >= 60 && minutes % 60 === 0) return tn('topic_duration_hours', minutes / 60)
  return tn('topic_duration_minutes', minutes)
}

export const daysWords = (days: number): string => tn('topic_duration_days', days)
