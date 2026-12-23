// Wire-shaped answers for tests and for looking at the topic UI before the server serves it. They follow
// docs/TOPICS_CONTRACT.md and are built from what the boards draw. Times are today, so day labels read the same way.

const at = (hour: number, minute = 0, daysAgo = 0) => {
  const d = new Date()
  d.setDate(d.getDate() - daysAgo)
  d.setHours(hour, minute, 0, 0)
  return d.toISOString()
}

export const REF = {
  factories: { id: 't-fact', tag: 'software-factories', name: 'Software factories' },
  website: { id: 't-site', tag: 'personal-website', name: 'Personal website' },
  laptop: { id: 't-lap', tag: 'laptop-host-update', name: 'Laptop host update' },
  portfolio: { id: 't-port', tag: 'portfolio-launch', name: 'Portfolio launch' },
}

export const message = (id: string, role: 'user' | 'assistant', content: string, hour: number, minute = 0, extra: Record<string, unknown> = {}) => ({
  message_id: id,
  thread_id: 'main',
  role,
  content,
  created_at: at(hour, minute),
  ...extra,
})

export const config = (enabled = true) => ({ contract: 1, enabled, fold_after_minutes: 60, settle_after_days: 7 })

const card = (topic: { id: string; tag: string; name: string }, n: number, over: Record<string, unknown>) => ({
  kind: 'card',
  item_id: `card-${topic.id}`,
  topic,
  fold_id: `f-${topic.id}`,
  count: n,
  first_message_id: `${topic.id}-first`,
  last_message_id: `${topic.id}-last`,
  stretches: 0,
  needs_owner: false,
  running: false,
  folded_at: at(14, 40),
  last_activity_at: at(12, 40),
  ...over,
})

/** The return from away on T-Phone-Away: three cards, then the owner's next question. */
export const awayView = () => ({
  contract: 1,
  view: 'topics',
  rev: 7,
  items: [
    card(REF.factories, 38, { line: 'Three critiques saved. Next: shrink dry run 1.', last_activity_at: at(12, 40), first_at: at(11, 2) }),
    card(REF.website, 52, { line: '3 PRs wait for your review.', needs_owner: true, last_activity_at: at(14, 10), first_at: at(13, 5) }),
    card(REF.laptop, 6, { line: 'Laptop is on 0.9.1 and reachable.', last_activity_at: at(14, 22), first_at: at(14, 15) }),
    { kind: 'message', item_id: 'msg-u9', message: message('u9', 'user', 'Can you clear my notifications?', 15, 0) },
    { kind: 'message', item_id: 'msg-a9', message: message('a9', 'assistant', 'I cannot clear them from this chat yet. Most repeat the same event.', 15, 1) },
  ],
  older: 'c1:older',
  newer: null,
})

/** A busy week (T-Phone-Scale): a group, a card that needs the owner, a group, a card, a plain exchange. */
export const scaleView = () => ({
  contract: 1,
  view: 'topics',
  rev: 9,
  items: [
    { kind: 'group', item_id: 'grp-mon', count: 5, topics: [{ id: 'g1', tag: 'taxes', name: 'Taxes' }, { id: 'g2', tag: 'supplier-quote', name: 'Supplier quote' }, { id: 'g3', tag: 'reminders', name: 'Reminders' }], fold_ids: ['f1', 'f2', 'f3', 'f4', 'f5'], first_at: at(9, 0, 3), last_at: at(17, 0, 3) },
    { kind: 'group', item_id: 'grp-am', count: 3, topics: [{ id: 'g6', tag: 'total-review', name: 'Total review' }, { id: 'g7', tag: 'family-server', name: 'Family server' }, { id: 'g8', tag: 'invoices', name: 'Invoices' }], fold_ids: ['f6', 'f7', 'f8'], first_at: at(8, 0), last_at: at(9, 30) },
    card({ id: 't-cd', tag: 'client-dashboard', name: 'Client dashboard' }, 31, { line: 'Waiting on your OK to send the report.', needs_owner: true, last_activity_at: at(11, 5), first_at: at(10, 20) }),
    card(REF.website, 52, { line: '3 PRs wait for your review.', needs_owner: true, last_activity_at: at(14, 10), first_at: at(13, 5) }),
    { kind: 'message', item_id: 'msg-u1', message: message('u1', 'user', 'Morning plan for tomorrow?', 15, 30) },
  ],
  older: null,
  newer: null,
})

/** Settled history (T-Phone-Settled): a #tag header above each stretch. */
export const settledView = () => ({
  contract: 1,
  view: 'topics',
  rev: 11,
  items: [
    { kind: 'tag_header', item_id: 'tag-port', topic: REF.portfolio, at: at(13, 58, 22) },
    { kind: 'message', item_id: 'msg-s1', message: message('s1', 'user', 'Work on my portfolio: UX, SEO and a few blog posts.', 13, 58) },
    { kind: 'message', item_id: 'msg-s2', message: message('s2', 'assistant', 'Started three helpers.', 13, 59) },
    { kind: 'tag_header', item_id: 'tag-fact', topic: REF.factories, at: at(12, 10, 22) },
    { kind: 'message', item_id: 'msg-s3', message: message('s3', 'user', 'Save the three critiques to the vault.', 12, 10) },
  ],
  older: null,
  newer: null,
})

export const flatView = () => ({
  contract: 1,
  view: 'flat',
  rev: 3,
  items: [{ kind: 'message', item_id: 'msg-1', message: message('m1', 'user', 'Hello', 10, 0) }],
  older: null,
  newer: null,
})

/** A folded earlier stretch: a marker. */
export const markerItem = () => ({
  kind: 'marker',
  item_id: 'mark-1',
  topic: REF.website,
  fold_id: 'f-old',
  count: 12,
  first_message_id: 'old-first',
  last_message_id: 'old-last',
  at: at(9, 0, 1),
})

