import { Link } from '@tanstack/react-router'
import { ChevronRight } from 'lucide-react'
import { relatedRows, RELATED, type SettingsRowDef } from '~/lib/settingsGroups'
import { useQuery } from '@tanstack/react-query'
import { fetchHello } from '~/lib/hello'
import { useInHub } from '~/lib/hubWindow'
import { t } from '~/strings'

function RelatedRow({ row }: { row: SettingsRowDef }) {
  if (!row.path) return null
  return (
    <Link to={row.path} className="a-li">
      <div className="a-li-main">
        <b>{t(row.label)}</b>
      </div>
      <ChevronRight className="a-ic a-muted" aria-hidden="true" />
    </Link>
  )
}

/**
 * The pages that left the Settings list, one tap below the page that holds them: Spending under AI keys, chat and
 * GitHub under Other devices, What HQ remembers and Reminders under What HQ may do.
 */
export function RelatedPages({ page }: { page: keyof typeof RELATED }) {
  const lite = useQuery({ queryKey: ['hello'], queryFn: ({ signal }) => fetchHello(signal) }).data?.edition === 'lite'
  const hub = useInHub()
  const rows = relatedRows(page, { lite, hub })
  if (rows.length === 0) return null
  return (
    <section className="flex flex-col gap-2" aria-label={t(RELATED[page].title)}>
      <h3 className="a-grp">{t(RELATED[page].title)}</h3>
      <div className="a-set">
        {rows.map((row) => (
          <RelatedRow key={row.id} row={row} />
        ))}
      </div>
    </section>
  )
}
