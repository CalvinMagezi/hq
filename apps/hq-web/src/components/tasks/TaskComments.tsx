import { useCallback, useEffect, useRef, useState } from 'react'
import { Loader2, Send } from 'lucide-react'
import type { TaskComment } from '~/lib/tasksApi'
import { addCommentClient, fetchCommentsClient, parseSqliteUtc } from '~/lib/tasksApi'
import { useWS } from '~/context/WebSocketContext'
import { t } from '~/strings'
import { SectionLabel } from './taskFields'
import { MarkdownViewer } from '../MarkdownViewer'
import { dayAndTime } from '~/lib/time'
import { failWords } from '~/lib/failWords'
import { LoadFailed } from '~/components/ui/LoadFailed'
import { useCatchUp } from '~/lib/useRefreshOn'
import './leaf.css'

/** A task's comment thread: loads, follows other tabs' comments live, and posts new ones. */
export function TaskComments({ taskId }: { taskId: string }) {
  const [comments, setComments] = useState<TaskComment[]>([])
  const [commentText, setCommentText] = useState('')
  const [postingComment, setPostingComment] = useState(false)
  const { subscribe } = useWS()

  // One post can set off several reloads; only the newest request may set the list.
  const latestLoad = useRef(0)
  const [loadState, setLoadState] = useState<'loading' | 'ready' | 'failed'>('loading')
  const [failure, setFailure] = useState<string | null>(null)

  const loadComments = useCallback(async () => {
    const load = ++latestLoad.current
    try {
      const res = await fetchCommentsClient(taskId)
      if (load !== latestLoad.current) return
      setComments(res.comments)
      setLoadState('ready')
    } catch {
      if (load === latestLoad.current) setLoadState((was) => (was === 'ready' ? was : 'failed'))
    }
  }, [taskId])

  useEffect(() => {
    loadComments()
    return subscribe((msg) => {
      // task:sync covers comments an agent added over MCP, which have no REST request to announce them.
      if ((msg.type === 'task:comment_added' && msg.task_id === taskId) || msg.type === 'task:sync') loadComments()
    })
  }, [taskId, subscribe, loadComments])

  useCatchUp(loadComments)

  const handlePostComment = async () => {
    const body = commentText.trim()
    // Enter twice while the first is on its way must not post it twice.
    if (!body || postingComment) return
    setPostingComment(true)
    setFailure(null)
    try {
      await addCommentClient(taskId, body)
      setCommentText('')
      await loadComments()
    } catch (e) {
      setFailure(failWords(e))
    } finally {
      setPostingComment(false)
    }
  }

  return (
    <div>
      <SectionLabel className="mb-2">Comments ({comments.length})</SectionLabel>
      <div className="a-card l-lines mb-3">
        {comments.map((c) => (
          <div key={c.id} className="a-drow l-tall l-col">
            <div className="l-row justify-between">
              <span className="a-body-sm-b">{c.author}</span>
              <span className="a-cap a-muted">
                {dayAndTime(parseSqliteUtc(c.created_at))}
              </span>
            </div>
            <div className="a-body-sm">
              <MarkdownViewer content={c.body} bare />
            </div>
          </div>
        ))}
        {loadState === 'failed' && <LoadFailed text={t('tasks_comments_failed')} onRetry={() => void loadComments()} />}
        {loadState === 'ready' && comments.length === 0 && <p className="a-body-sm a-muted l-pad">{t('tasks_no_comments')}</p>}
      </div>
      <div className="flex items-center gap-2">
        <input
          value={commentText}
          onChange={(e) => setCommentText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') handlePostComment()
          }}
          placeholder={t('tasks_add_comment')}
          aria-label={t('tasks_add_comment')}
          className="a-input flex-1"
        />
        <button
          type="button"
          onClick={handlePostComment}
          disabled={postingComment || !commentText.trim()}
          aria-label={t('chat_send')}
          className="a-ib sm"
        >
          {postingComment ? <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> : <Send className="a-ic sm" aria-hidden="true" />}
        </button>
      </div>
      {failure && <p role="alert" className="a-body-sm a-warn-t l-pad">{t('tasks_comment_failed', { reason: failure })}</p>}
    </div>
  )
}
