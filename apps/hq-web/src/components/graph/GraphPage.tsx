import { useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { Maximize, Minus, Plus, Search, X } from 'lucide-react'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { Panes } from '~/components/ui/Panes'
import { readEmbedFlag } from '~/lib/embedHost'
import { fetchGraph, findNodes, LIST, neighbours, NOTE, shownMask, type GraphData } from '~/lib/graphData'
import { keepPlace, takePlace } from '~/lib/graphPlace'
import { phoneLink } from '~/lib/routes'
import { t } from '~/strings'
import { GraphCanvas, type GraphHandle } from './GraphCanvas'

/** How many joined things the card lists before saying how many more. */
const LISTED = 40

const kindWord = (data: GraphData, i: number) => {
  const [kind, , , , done] = data.nodes[i]
  if (kind === NOTE) return t('graph_note')
  if (kind === LIST) return t('graph_list')
  return done ? t('graph_done_task') : t('graph_task')
}

/** The owner's notes and tasks, drawn as one picture of what is linked to what. */
export function GraphPage() {
  const [finished, setFinished] = useState(false)
  const graph = useQuery({ queryKey: ['graph', finished], queryFn: () => fetchGraph(finished), placeholderData: (was) => was })
  const data = graph.data
  return (
    <Panes
      className="gr-panes"
      detailLabel={t('graph_title')}
      detail={
        <>
          {!data && graph.isPending && <p role="status" className="gr-note a-body-sm a-muted">{t('graph_loading')}</p>}
          {!data && graph.isError && (
            <div className="gr-note">
              <LoadFailed text={t('graph_load_failed')} onRetry={() => void graph.refetch()} />
            </div>
          )}
          {data && <Picture data={data} finished={finished} onFinished={setFinished} />}
        </>
      }
    />
  )
}

function Picture({ data, finished, onFinished }: { data: GraphData; finished: boolean; onFinished: (on: boolean) => void }) {
  const navigate = useNavigate()
  const canvas = useRef<GraphHandle>(null)
  const [notes, setNotes] = useState(true)
  const [tasks, setTasks] = useState(true)
  const [query, setQuery] = useState('')
  const [came] = useState(takePlace)
  // Chosen by id, so a reload or the Done switch keeps the same thing chosen.
  const [chosen, setChosen] = useState<string | null>(came?.id ?? null)

  const mask = useMemo(() => shownMask(data, notes, tasks), [data, notes, tasks])
  const joined = useMemo(() => neighbours(data), [data])
  const found = useMemo(() => data.nodes.findIndex((n) => n[1] === chosen), [data, chosen])
  const selected = found >= 0 && mask[found] ? found : -1
  const hits = useMemo(() => findNodes(data, query, mask), [data, query, mask])

  const select = (i: number) => setChosen(i >= 0 ? data.nodes[i][1] : null)
  const goTo = (i: number) => {
    select(i)
    setQuery('')
    canvas.current?.show(i)
  }
  const open = (i: number) => {
    const [kind, id] = data.nodes[i]
    if (kind === LIST) return
    const cam = canvas.current?.camera()
    if (cam) keepPlace({ id, cam })
    // The phone app opens notes and tasks in its own screens, by these links.
    const onPhone = readEmbedFlag() ? phoneLink(`/${kind === NOTE ? 'notes' : 'tasks'}/${id.split('/').map(encodeURIComponent).join('/')}`) : null
    if (onPhone) window.location.assign(onPhone)
    else if (kind === NOTE) void navigate({ to: '/notes/$', params: { _splat: id } })
    else void navigate({ to: '/tasks/$id', params: { id } })
  }

  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === 'Escape' && setChosen(null)
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [])

  const near = selected >= 0 ? joined[selected].filter((i) => mask[i]) : []
  const more = Math.max(0, near.length - LISTED)

  return (
    <div className="gr">
      <div className="gr-bar">
        <form
          className="a-search gr-find"
          role="search"
          onSubmit={(e) => {
            e.preventDefault()
            if (hits.length) goTo(hits[0])
          }}
        >
          <Search className="a-ic sm" aria-hidden="true" />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t('graph_find')} aria-label={t('graph_find')} autoComplete="off" />
        </form>
        <div className="gr-chips">
          <button type="button" className="a-chip" aria-pressed={notes} onClick={() => setNotes(!notes)}>
            <i className="gr-dot is-note" aria-hidden="true" />
            {t('graph_notes')}
          </button>
          <button type="button" className="a-chip" aria-pressed={tasks} onClick={() => setTasks(!tasks)}>
            <i className="gr-dot is-task" aria-hidden="true" />
            {t('graph_tasks')}
          </button>
          <button type="button" className="a-chip" aria-pressed={finished} onClick={() => onFinished(!finished)}>
            <i className="gr-dot is-done" aria-hidden="true" />
            {t('graph_finished')}
          </button>
        </div>
        {query.trim() !== '' && (
          <ul className="gr-hits">
            {hits.length === 0 && <li className="a-body-sm a-muted">{t('graph_none_found')}</li>}
            {hits.map((i) => (
              <li key={data.nodes[i][1]}>
                <button type="button" onClick={() => goTo(i)}>
                  <span>{data.nodes[i][2]}</span>
                  <small>{kindWord(data, i)}</small>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>

      <div className="gr-stage">
        <GraphCanvas ref={canvas} data={data} mask={mask} selected={selected} from={came?.cam ?? null} onSelect={select} onOpen={open} />
        {!data.ready && <p role="status" className="gr-over a-body-sm">{t('graph_reading')}</p>}
        {data.ready && data.nodes.length === 0 && <p className="gr-over a-body-sm">{t('graph_empty')}</p>}
        <div className="gr-zoom">
          <button type="button" className="a-ib sm" aria-label={t('graph_zoom_in')} title={t('graph_zoom_in')} onClick={() => canvas.current?.zoom(1.6)}>
            <Plus className="a-ic sm" aria-hidden="true" />
          </button>
          <button type="button" className="a-ib sm" aria-label={t('graph_zoom_out')} title={t('graph_zoom_out')} onClick={() => canvas.current?.zoom(1 / 1.6)}>
            <Minus className="a-ic sm" aria-hidden="true" />
          </button>
          <button type="button" className="a-ib sm" aria-label={t('graph_fit')} title={t('graph_fit')} onClick={() => canvas.current?.fit()}>
            <Maximize className="a-ic sm" aria-hidden="true" />
          </button>
        </div>
      </div>

      {selected >= 0 && (
        <section className="gr-card" aria-label={data.nodes[selected][2]}>
          <header>
            <div>
              <b>{data.nodes[selected][2]}</b>
              <small>
                {kindWord(data, selected)}
                {data.nodes[selected][0] !== LIST && data.groups[data.nodes[selected][3]] ? ` · ${data.groups[data.nodes[selected][3]]}` : ''}
              </small>
            </div>
            {data.nodes[selected][0] !== LIST && (
              <button type="button" className="a-btn primary" onClick={() => open(selected)}>
                {t('graph_open')}
              </button>
            )}
            <button type="button" className="a-ib sm" aria-label={t('graph_close')} onClick={() => setChosen(null)}>
              <X className="a-ic sm" aria-hidden="true" />
            </button>
          </header>
          {near.length === 0 ? (
            <p className="a-body-sm a-muted">{t('graph_alone')}</p>
          ) : (
            <ul>
              {near.slice(0, LISTED).map((i) => (
                <li key={data.nodes[i][1]}>
                  <button type="button" onClick={() => goTo(i)}>
                    <span>{data.nodes[i][2]}</span>
                    <small>{kindWord(data, i)}</small>
                  </button>
                </li>
              ))}
              {more ? <li className="a-body-sm a-muted">{t('graph_more', { n: more })}</li> : null}
            </ul>
          )}
        </section>
      )}
    </div>
  )
}
