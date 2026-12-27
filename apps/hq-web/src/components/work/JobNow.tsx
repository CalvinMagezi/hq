import { Check } from 'lucide-react'
import { t } from '~/strings'
import { liveText, stepText } from '~/lib/stepText'
import type { WorkItem } from '~/lib/workApi'

/** Inside a running job: what it is doing now, the steps behind it, and where the answer will land. */
export function JobNow({ item }: { item: WorkItem }) {
  // The running step heads the card, so only finished ones are listed under it.
  const current = item.onHelper ? t('work_on_helper') : item.now ? liveText(item.now) : t('work_working')
  const done = item.steps.filter((s) => s.done)
  return (
    <>
      <section className="a-card hq-atwork-now" aria-label={t('work_now')}>
        <span className="a-cap a-muted">{t('work_now')}</span>
        <b className="a-body hq-atwork-doing">
          <span className="a-spin" aria-hidden="true" />
          {current}
        </b>
        {done.length > 0 && (
          <ol>
            {done.map((step, i) => (
              <li key={i} className="a-body-sm">
                <Check className="a-ic xs" aria-hidden="true" />
                {stepText(step.words)}
              </li>
            ))}
          </ol>
        )}
      </section>
      <p className="a-cap a-muted hq-atwork-comes">{t('work_answer_comes')}</p>
    </>
  )
}
