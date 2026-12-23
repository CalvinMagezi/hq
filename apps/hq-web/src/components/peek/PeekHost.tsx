import { closePeek, usePeek } from '~/lib/peek'
import { HelperPeek } from './HelperPeek'
import { TaskPeek } from './TaskPeek'

/** The one place a peek is drawn, above whatever page is showing. */
export function PeekHost() {
  const target = usePeek()
  if (!target) return null
  const Peek = target.kind === 'task' ? TaskPeek : HelperPeek
  return <Peek key={`${target.kind}:${target.id}`} id={target.id} onClose={closePeek} />
}
