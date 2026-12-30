// The talk window: what a first talk needs, the talk itself, and what came of it.
import { plainError } from '../plainError'
import { fillStrings } from '../htmlStrings'
import { t, tn, type StringKey } from '../../../../hq-web/src/strings'
import { apply, newTalk, percent, seconds, size, type Job, type Talk } from './state'
import type { Backend, Card, Ears, Ended, Have, Listening, NoTalk, Plan, Push, Shown, Status } from './types'

const VOICES: [number, StringKey][] = [[0, 'talk_voice_one'], [5, 'talk_voice_two']]
const LENDS: [boolean, StringKey][] = [
  [false, 'talk_lend_off'],
  [true, 'talk_lend_on'],
]
const SOUNDS: [Listening, StringKey][] = [
  ['auto', 'talk_sound_auto'],
  ['earbuds', 'talk_sound_earbuds'],
  ['speaker', 'talk_sound_speaker'],
]
const NO_PARTS = {
  no_room: 'talk_no_room',
  no_network: 'talk_no_network',
  wrong: 'talk_no_wrong',
  not_kept: 'talk_no_kept',
} as const
const TROUBLE = {
  parts: 'talk_fail_parts',
  no_microphone: 'talk_fail_microphone',
  silent: 'talk_fail_silent',
  no_speaker: 'talk_fail_speaker',
  voice: 'talk_fail_voice',
} as const
const SLIP = {
  no_answer: 'talk_slip_no_answer',
  no_line: 'talk_slip_no_line',
  no_hq: 'talk_slip_no_hq',
  not_handed: 'talk_slip_not_handed',
} as const
const CAME = {
  working: 'talk_job_working',
  done: 'talk_job_done',
  failed: 'talk_job_failed',
  needs_tap: 'talk_job_needs_tap',
} as const
const TONE = { working: 'working', done: 'ready', failed: 'danger', needs_tap: 'needs' } as const
const STATE = { listening: 'talk_listening', thinking: 'talk_thinking', speaking: 'talk_speaking' } as const
/** While something is missing or away, how often the window looks again. */
const LOOK_AGAIN_MS = 4_000
/** The sound of a quiet room still shows a small dot. */
const QUIET_ORB = 0.35

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text = ''): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag)
  if (className) node.className = className
  if (text) node.textContent = text
  return node
}

function button(className: string, label: string, onPress: () => void): HTMLButtonElement {
  const b = el('button', className, label)
  b.type = 'button'
  b.addEventListener('click', onPress)
  return b
}

function icon(here: boolean): SVGSVGElement {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('class', 'a-ic sm')
  svg.setAttribute('aria-hidden', 'true')
  const path = document.createElementNS(svg.namespaceURI, 'path')
  path.setAttribute('d', here ? 'M5 12.5l4.5 4.5L19 7.5' : 'M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0-16')
  svg.append(path)
  return svg
}

export function startPage(app: Backend) {
  let status: Status | null = null
  let talk: Talk | null = null
  let looking = 0

  const setupError = (text: string) => ($('setup-error').textContent = text)

  async function guarded(work: () => Promise<unknown>) {
    try {
      setupError('')
      await work()
    } catch (e) {
      setupError(plainError(e))
    }
  }

  async function look() {
    window.clearTimeout(looking)
    try {
      status = await app.status()
    } catch (e) {
      setupError(plainError(e))
    }
    draw()
    if (!talk && status && !ready(status)) looking = window.setTimeout(look, LOOK_AGAIN_MS)
  }

  const ready = (s: Status) => s.in_build && s.parts.ready && s.thinks.is === 'with' && s.hub === 'ready'

  function choose(change: { voice?: number; ears?: Ears; listening?: Listening }) {
    if (!status) return Promise.resolve()
    const next = { ...status.choices, ...change }
    status = { ...status, choices: next }
    draw()
    return guarded(() => app.choose(next.voice, next.ears, next.listening))
  }

  async function lend(on: boolean) {
    await guarded(() => app.lend(on))
    await look()
  }

  async function begin() {
    talk = newTalk()
    draw()
    try {
      await app.begin()
    } catch (e) {
      talk = null
      setupError(whyNot(e))
      await look()
      $('start').focus()
    }
  }

  function need(name: string, line: string, here: boolean, ...act: Node[]): HTMLElement {
    const row = el('div', here ? 'talk-need is-here' : 'talk-need')
    const words = el('div')
    words.append(el('b', '', name), el('p', 'talk-note', line))
    row.append(icon(here), words)
    if (act.length) {
      const box = el('div', 'talk-need-do')
      box.append(...act)
      row.append(box)
    }
    return row
  }

  function parts(s: Status): HTMLElement {
    const name = t('talk_need_parts')
    if (s.parts.ready) return need(name, t('talk_need_parts_here'), true)
    if (s.fetching) {
      const bar = el('div', 'a-prog blue')
      bar.id = 'parts-bar'
      bar.setAttribute('role', 'progressbar')
      const fill = document.createElement('u')
      bar.append(fill)
      const row = need(name, '', false, bar, button('a-btn quiet compact', t('talk_need_parts_stop'), () => guarded(app.stopFetching).then(look)))
      row.querySelector('p')!.id = 'parts-line'
      queueMicrotask(() => progress(s.parts))
      return row
    }
    const get = (ears: Ears) => async () => {
      await choose({ ears })
      await guarded(app.fetch)
      await look()
    }
    const line = s.no_parts ? t(NO_PARTS[s.no_parts]) : t('talk_need_parts_line', { size: size(s.to_fetch.careful) })
    return need(
      name,
      line,
      false,
      button('a-btn compact', t('talk_need_parts_get', { size: size(s.to_fetch.careful) }), get('nemotron')),
      button('a-btn quiet compact', t('talk_need_parts_small', { size: size(s.to_fetch.small) }), get('kroko')),
    )
  }

  function progress(have: Have) {
    const line = document.getElementById('parts-line')
    const bar = document.getElementById('parts-bar')
    if (!line || !bar) return
    const done = percent(have)
    line.textContent = t('talk_need_parts_on', { percent: done })
    bar.setAttribute('aria-valuenow', String(done))
    ;(bar.firstElementChild as HTMLElement).style.width = `${done}%`
  }

  function needs(s: Status): HTMLElement[] {
    if (!s.in_build) return [need(t('talk_need_parts'), t('talk_need_build'), false)]
    const thinks = s.thinks
    const model =
      thinks.is === 'with'
        ? need(t('talk_need_model'), t('talk_need_model_here', { model: thinks.model }), true)
        : need(
            t('talk_need_model'),
            thinks.is === 'no_model' ? t('talk_need_model_get', { model: thinks.get }) : t('talk_need_model_server'),
            false,
          )
    const hub = { ready: 'talk_need_hq_here', sign_in: 'talk_need_hq_sign_in', away: 'talk_need_hq_away' } as const
    const out = [el('h2', 'a-label', t('talk_need_title')), parts(s), model, need(t('talk_need_hq'), t(hub[s.hub]), s.hub === 'ready')]
    // The phone needs only the model of this computer, so this does not wait for the rest.
    if (thinks.is === 'with') out.push(lending(s))
    return out
  }

  function choice<T>(title: string, of: [T, StringKey][], now: T, pick: (value: T) => void, note = ''): HTMLElement {
    const box = el('div', 'talk-choice')
    const row = el('div', 'a-seg')
    row.setAttribute('role', 'group')
    row.setAttribute('aria-label', title)
    for (const [value, key] of of) {
      const b = button('a-seg-item', t(key), () => pick(value))
      b.setAttribute('aria-pressed', String(value === now))
      row.append(b)
    }
    box.append(el('span', 'a-label', title), row)
    if (note) box.append(el('p', 'talk-note', note))
    return box
  }

  const lending = (s: Status) => choice(t('talk_lend'), LENDS, s.choices.lend, (on) => void lend(on), t('talk_lend_note'))

  function choices(s: Status): HTMLElement[] {
    const { voice, listening } = s.choices
    const out = [
      choice(t('talk_voice'), VOICES, voice, (v) => void choose({ voice: v })),
      choice(t('talk_sound'), SOUNDS, listening, (v) => void choose({ listening: v }), t('talk_sound_note')),
      lending(s),
    ]
    const usual = s.usual
    if (usual) out.push(el('p', 'talk-note', t('talk_usual', { half: seconds(usual.half_within), most: seconds(usual.most_within) })))
    out.push(el('p', 'talk-note', t('talk_mic_note')))
    return out
  }

  function drawSetup() {
    if (!status) return
    const all = ready(status)
    const start = $<HTMLButtonElement>('start')
    const appeared = all && start.hidden
    start.hidden = !all
    redraw('needs', all ? null : [status], () => (all ? [] : needs(status!)))
    $('choices').hidden = !all
    redraw('choices', all ? [status.choices, status.usual] : null, () => (all ? choices(status!) : []))
    if (appeared) start.focus()
  }

  function drawTalk(now: Talk) {
    const root = $('talk')
    const live = now.phase === 'on'
    root.dataset.now = live && !now.muted ? now.state : 'waiting'
    const words = now.phase === 'opening' ? 'talk_getting_ready' : now.phase === 'closing' ? 'talk_closing' : now.muted && now.state === 'listening' ? 'talk_muted' : STATE[now.state]
    setText('state', t(words))
    drawLevel(now)
    $('off-record').setAttribute('aria-pressed', String(now.offRecord))
    $('off-note').hidden = !now.offRecord
    $('planning').setAttribute('aria-pressed', String(now.planning))
    redraw('plan', [now.planning, now.plan], () => plan(now.planning, now.plan))
    const mute = $<HTMLButtonElement>('mute')
    mute.textContent = t(now.muted ? 'talk_unmute' : 'talk_mute')
    mute.setAttribute('aria-pressed', String(now.muted))
    for (const id of ['mute', 'planning', 'off-record', 'typed']) $<HTMLButtonElement>(id).disabled = !live
    $<HTMLButtonElement>('quiet').disabled = !(live && now.state === 'speaking')
    $<HTMLButtonElement>('end').disabled = now.phase === 'closing'
    setText('slip', now.slip ? t(SLIP[now.slip]) : '')
    redraw('jobs', now.jobs, () => now.jobs.map(job))
    redraw('cards', live ? [now.cards, now.older] : null, () => (live ? waiting(now) : []))
    drawWords(now)
  }

  function drawLevel(now: Talk) {
    const loud = now.state === 'listening' ? Math.min(1, QUIET_ORB + now.level / 100) : QUIET_ORB
    $('talk').style.setProperty('--level', loud.toFixed(2))
  }

  function job(j: Job): HTMLElement {
    const row = el('div', 'talk-job')
    row.append(el('span', '', j.words), el('span', `a-state ${TONE[j.came]}`, t(CAME[j.came])))
    if (j.came === 'needs_tap' && !talk?.cards.length) {
      row.append(button('a-btn quiet compact', t('talk_job_open'), () => void app.openHq(true)))
    }
    return row
  }

  /** The notes so far. They stay in sight when planning is turned off again. */
  function plan(on: boolean, p: Plan): HTMLElement[] {
    const parts = ([['talk_plan_decided', p.decided], ['talk_plan_steps', p.steps], ['talk_plan_open', p.open]] as const).filter(([, points]) => points.length > 0)
    if (!p.goal && parts.length === 0) return on ? [el('p', 'talk-note', t('talk_plan_empty'))] : []
    const out: HTMLElement[] = []
    if (p.about) out.push(el('b', '', p.about))
    if (p.goal) out.push(el('p', '', p.goal))
    for (const [title, points] of parts) {
      const list = el(title === 'talk_plan_steps' ? 'ol' : 'ul')
      list.append(...points.map((point) => el('li', '', point)))
      out.push(el('h3', 'a-label', t(title)), list)
    }
    return out
  }

  function waiting(now: Talk): HTMLElement[] {
    const rows = now.cards.map(card)
    if (now.older > 0) {
      const row = el('div', 'talk-job')
      row.append(
        el('span', '', tn('talk_waiting_older', now.older)),
        button('a-btn quiet compact', t('talk_job_open'), () => void app.openHq(true)),
      )
      rows.push(row)
    }
    return rows
  }

  /** A question's options answer it. Everything else is allowed on its own card in HQ, never here. */
  function card(c: Card): HTMLElement {
    const box = el('div', 'talk-card')
    box.append(el('b', '', c.question?.text ?? c.title))
    if (!c.question && c.about) box.append(el('p', 'talk-note', c.about))
    const acts = el('div', 'talk-card-do')
    for (const o of c.question?.options ?? []) {
      acts.append(button('a-btn secondary compact', o.label, () => void app.act({ act: 'pick', card: c.id, option: o.id })))
    }
    if (!c.question) acts.append(button('a-btn secondary compact', t('talk_job_open'), () => void app.openHq(true)))
    if (c.declines) {
      const no = t(c.question ? 'talk_card_dismiss' : 'notice_action_decline')
      acts.append(button('a-btn quiet compact', no, () => void app.act({ act: 'decline', card: c.id })))
    }
    box.append(acts)
    return box
  }

  function drawWords(now: Talk) {
    const box = $('words')
    // Follows the talk unless the person has scrolled up to read.
    const follows = box.scrollHeight - box.scrollTop - box.clientHeight < 40
    const rows = now.lines.map((l) => el('p', 'talk-line is-' + l.who, l.text))
    if (now.partial) rows.push(el('p', 'talk-line is-owner is-now', now.partial))
    if (now.saying) rows.push(el('p', 'talk-line is-hq is-now', now.saying))
    if (now.looking) rows.push(el('p', 'talk-note', t('talk_looking', { words: now.looking })))
    if (rows.length === 0 && now.phase === 'on') rows.push(el('p', 'talk-note', t('talk_first')))
    redraw('words', rows.map((r) => [r.className, r.textContent]), () => rows)
    if (follows) box.scrollTop = box.scrollHeight
  }

  function drawOver(how: Ended, lines: Talk['lines']) {
    const saved = how.how === 'saved'
    const title = { saved: 'talk_over_saved', nothing: 'talk_over_nothing', not_saved: 'talk_over_not_saved', failed: 'talk_over_nothing' } as const
    setText('over-title', t(how.how === 'failed' && lines.length > 0 ? 'talk_over_saved' : title[how.how]))
    setText('over-note', how.how === 'failed' ? t(TROUBLE[how.why]) : '')
    $('over-open').hidden = !(saved || (how.how === 'failed' && lines.length > 0))
    $('over-forget').hidden = !saved
    $('over-copy').hidden = how.how !== 'not_saved' || lines.length === 0
  }

  function draw() {
    const over = talk?.phase === 'over'
    $('setup').hidden = talk !== null
    $('on').hidden = !talk || over
    $('over').hidden = !over
    if (!talk) return drawSetup()
    if (!over) return drawTalk(talk)
    $('talk').dataset.now = 'over'
  }

  function take(shown: Shown) {
    talk = apply(talk ?? newTalk(), shown)
    if (shown.show === 'level') return drawLevel(talk)
    draw()
    if (shown.show === 'ended') {
      drawOver(shown.how, talk.lines)
      $('over-title').focus()
    }
  }

  app.onPush((push: Push) => {
    if ('show' in push) return take(push)
    if ('parts' in push) return progress(push.parts)
    // The window was opened again: a talk that is over makes room for the next.
    if (talk?.phase === 'over' && document.visibilityState === 'visible') talk = null
    void look()
  })

  $('start').addEventListener('click', () => void begin())
  $('again').addEventListener('click', () => {
    if (status && !ready(status)) {
      talk = null
      return void look()
    }
    void begin()
  })
  $('mute').addEventListener('click', () => talk && void app.act({ act: 'mute', on: !talk.muted }))
  $('planning').addEventListener('click', () => talk && void app.act({ act: 'plan', on: !talk.planning }))
  $('off-record').addEventListener('click', () => talk && void app.act({ act: 'off_record', on: !talk.offRecord }))
  $('quiet').addEventListener('click', () => void app.act({ act: 'quiet' }))
  $('end').addEventListener('click', () => {
    void app.act({ act: 'end' })
    // The app is still getting ready: it ends as soon as it can hear that.
    if (talk) talk = { ...talk, phase: 'closing' }
    draw()
  })
  $('type').addEventListener('submit', (e) => {
    e.preventDefault()
    const box = $<HTMLInputElement>('typed')
    const text = box.value.trim()
    if (!text) return
    box.value = ''
    void app.act({ act: 'type', text })
  })
  $('over-open').addEventListener('click', () => void app.openHq(false))
  $('over-copy').addEventListener('click', async () => {
    const lines = (talk?.lines ?? []).map((l) => `${l.who === 'owner' ? t('talk_you') : 'HQ'}: ${l.text}`)
    await navigator.clipboard.writeText(lines.join('\n'))
    setText('over-note', t('talk_over_copied'))
  })
  $('over-forget').addEventListener('click', async () => {
    try {
      await app.forget()
      $('over-forget').hidden = true
      setText('over-note', t('talk_over_forgotten'))
    } catch (e) {
      setText('over-note', plainError(e))
    }
  })

  fillStrings(document)
  void look()
}

function whyNot(e: unknown): string {
  const why = {
    going: 'talk_no_going',
    not_in_build: 'talk_need_build',
    parts: 'talk_fail_parts',
    no_model: 'talk_slip_no_answer',
    no_server: 'talk_need_model_server',
    sign_in: 'talk_need_hq_sign_in',
    no_hq: 'talk_need_hq_away',
    old_hq: 'talk_no_old_hq',
    voice: 'talk_fail_voice',
  } as const satisfies Record<NoTalk, StringKey>
  return typeof e === 'string' && e in why ? t(why[e as NoTalk]) : plainError(e)
}

/** Sets words only when they changed, so a screen reader is not told the same thing again. */
function setText(id: string, text: string) {
  if ($(id).textContent !== text) $(id).textContent = text
}

const drawn = new Map<string, string>()
function redraw(id: string, from: unknown, build: () => Node[]) {
  const now = JSON.stringify(from) ?? ''
  if (drawn.get(id) === now) return
  drawn.set(id, now)
  $(id).replaceChildren(...build())
}
