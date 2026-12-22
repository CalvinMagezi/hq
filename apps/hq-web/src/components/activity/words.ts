import type { Change, Thing, Via } from '~/lib/agentActivityApi'
import { STATUS_LABELS, type TaskStatus } from '~/lib/tasksApi'
import { stepText } from '~/lib/stepText'
import { t, tn, type StringKey } from '~/strings'

const capitalised = (s: string) => s.slice(0, 1).toUpperCase() + s.slice(1)

/** The name on a chip: one person's, or the group a helper belongs to. */
export function chipName(who: { name: string; via: Via }): string {
  if (who.via === 'helper') return who.name ? t('act_who_helpers', { name: capitalised(who.name) }) : t('act_who_helpers_plain')
  if (who.name) return who.name
  if (who.via === 'shared_key') return t('act_who_shared_key')
  if (who.via === 'device') return t('act_who_device')
  if (who.via === 'connection') return t('act_who_connection')
  return t('act_who_owner')
}

/** The name on a row: a helper's own where it has one. */
export function rowName(thing: { who_name: string; who: string; via: Via }): string {
  if (thing.via !== 'helper') return chipName({ name: thing.who_name, via: thing.via })
  return thing.who_name || chipName({ name: thing.who.replace(/^helper:/, ''), via: 'helper' })
}

const FIELDS: Record<string, StringKey> = {
  title: 'act_field_title',
  description: 'act_field_description',
  status: 'act_field_status',
  priority: 'act_field_priority',
  due_date: 'act_field_due',
  start_date: 'act_field_start',
  estimate_minutes: 'act_field_estimate',
  blocked_reason: 'act_field_blocked',
  waiting_on: 'act_field_waiting',
  parent_task_id: 'act_field_parent',
  tags: 'act_field_tags',
  assignees: 'act_field_assignees',
  hold: 'act_field_hold',
}

/** Long text says only that it changed. */
const LONG_FIELDS = new Set(['title', 'description', 'blocked_reason'])

function valueText(field: string, value: unknown): string {
  if (value === null || value === undefined || value === '' || (Array.isArray(value) && value.length === 0)) return t('act_value_none')
  if (field === 'status') return STATUS_LABELS[value as TaskStatus] ?? String(value)
  return Array.isArray(value) ? value.join(', ') : String(value)
}

export function changeText({ field, before, after }: Change): string {
  if (field === 'shelved') return t(after ? 'act_shelved' : 'act_unshelved')
  if (field === 'archived' && after) return t('act_archived')
  const name = FIELDS[field] ? t(FIELDS[field]) : capitalised(field.replace(/_/g, ' '))
  if (LONG_FIELDS.has(field)) return t('act_edited', { field: name })
  return t('act_moved', { field: name, before: valueText(field, before), after: valueText(field, after) })
}

const OWN_STEPS: Record<string, StringKey> = { task_claim: 'act_claimed', task_release: 'act_released' }

/** Everything one of them did to one thing, as short lines. */
export function didLines(thing: Thing): string[] {
  const lines: string[] = []
  const said = new Set<string>()
  const add = (line: string, count: number) => {
    if (said.has(line)) return
    said.add(line)
    lines.push(count > 1 ? t('act_times', { step: line, n: count }) : line)
  }
  for (const step of thing.steps) {
    const done = step.count - step.failed
    if (done <= 0) continue
    // The field lines below already say what an update changed.
    if (step.tool === 'task_update' && thing.changes.length > 0) continue
    add(OWN_STEPS[step.tool] ? t(OWN_STEPS[step.tool]) : stepText(step.words), done)
  }
  for (const change of thing.changes) add(changeText(change), 1)
  if (thing.opened > 0) lines.push(tn('act_opened_times', thing.opened))
  return lines
}
