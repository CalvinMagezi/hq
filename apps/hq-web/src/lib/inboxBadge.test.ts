import { expect, test } from 'bun:test'
import { inboxBadge, titleWithWaiting } from './inboxBadge'
import { useHQStore } from '~/store/hqStore'

test('zero, negative and non-finite counts hide the badge', () => {
  expect(inboxBadge(0)).toBeNull()
  expect(inboxBadge(-3)).toBeNull()
  expect(inboxBadge(NaN)).toBeNull()
})

test('positive counts show the number with accessible text', () => {
  expect(inboxBadge(1)).toEqual({ label: '1', aria: '1 unread notification' })
  expect(inboxBadge(7)).toEqual({ label: '7', aria: '7 unread notifications' })
})

test('large counts are capped in the label but exact in the aria text', () => {
  expect(inboxBadge(99)?.label).toBe('99')
  expect(inboxBadge(100)?.label).toBe('99+')
  expect(inboxBadge(1234)).toEqual({ label: '99+', aria: '1234 unread notifications' })
})

test('badge follows the store count the desktop indicator reads', () => {
  const { setNotificationCounts } = useHQStore.getState()
  setNotificationCounts(0, 0)
  expect(inboxBadge(useHQStore.getState().unreadNotificationsCount)).toBeNull()
  setNotificationCounts(4, 1)
  expect(inboxBadge(useHQStore.getState().unreadNotificationsCount)?.label).toBe('4')
  setNotificationCounts(150, 1)
  expect(inboxBadge(useHQStore.getState().unreadNotificationsCount)?.label).toBe('99+')
})

test('Activity counts the unread updates the server names, or what is left after the requests from an older HQ', () => {
  const { setNotificationCounts } = useHQStore.getState()
  setNotificationCounts(282, 2, 18)
  expect(useHQStore.getState().unreadUpdatesCount).toBe(18)
  setNotificationCounts(5, 2)
  expect(useHQStore.getState().unreadUpdatesCount).toBe(3)
  setNotificationCounts(0, 0)
})

test('the page title carries the count of things waiting, and is plain when none wait', () => {
  expect(titleWithWaiting('Chat · HQ', 0)).toBe('Chat · HQ')
  expect(titleWithWaiting('Chat · HQ', NaN)).toBe('Chat · HQ')
  expect(titleWithWaiting('Chat · HQ', 3)).toBe('(3) Chat · HQ')
  expect(titleWithWaiting('Chat · HQ', 250)).toBe('(99+) Chat · HQ')
})
