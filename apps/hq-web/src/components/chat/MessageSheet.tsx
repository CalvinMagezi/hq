import { Check, Copy, Eraser, FilePlus, GitBranch, ListChecks, Reply, Search, Star } from 'lucide-react'
import { t } from '~/strings'
import { Sheet } from '../ui/Sheet'

interface Props {
  starred: boolean
  onClose: () => void
  onReply?: () => void
  onStar?: () => void
  onCopy: () => void
  copied: boolean
  onSave?: () => void
  onMakeTask?: () => void
  onScrub?: () => void
  onUsed?: () => void
  onFold?: () => void
}

/** What a touch screen offers on a message held down: the same actions as the row of buttons on a desktop, each a full-width row. */
export function MessageSheet({ starred, onClose, onReply, onStar, onCopy, copied, onSave, onMakeTask, onScrub, onUsed, onFold }: Props) {
  // A row does its work and then the sheet goes away, so the thread is where the person left it.
  const act = (run: () => void) => () => {
    onClose()
    run()
  }
  return (
    <Sheet title={t('chat_msg_sheet_title')} placement="bottom" onClose={onClose}>
      <div className="hq-msg-sheet">
        {onReply && (
          <button type="button" className="a-row" onClick={act(onReply)}>
            <Reply className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('chat_reply')}</b></span>
          </button>
        )}
        {onStar && (
          <button type="button" className="a-row" aria-pressed={starred} onClick={act(onStar)}>
            <Star className={`a-ic sm${starred ? ' hq-starred' : ''}`} aria-hidden="true" />
            <span className="a-row-main"><b>{starred ? t('chat_unstar') : t('chat_star')}</b></span>
          </button>
        )}
        <button type="button" className="a-row" onClick={act(onCopy)}>
          {copied ? <Check className="a-ic sm a-ok-t" aria-hidden="true" /> : <Copy className="a-ic sm" aria-hidden="true" />}
          <span className="a-row-main"><b>{t('chat_copy')}</b></span>
        </button>
        {onSave && (
          <button type="button" className="a-row" onClick={act(onSave)}>
            <FilePlus className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('chat_save_vault')}</b></span>
          </button>
        )}
        {onMakeTask && (
          <button type="button" className="a-row" onClick={act(onMakeTask)}>
            <ListChecks className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('chat_make_task')}</b></span>
          </button>
        )}
        {onScrub && (
          <button type="button" className="a-row" onClick={act(onScrub)}>
            <Eraser className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('secret_scrub_action')}</b></span>
          </button>
        )}
        {onFold && (
          <button type="button" className="a-row" onClick={act(onFold)}>
            <GitBranch className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('topic_fold_action')}</b></span>
          </button>
        )}
        {onUsed && (
          <button type="button" className="a-row" onClick={act(onUsed)}>
            <Search className="a-ic sm" aria-hidden="true" />
            <span className="a-row-main"><b>{t('chat_what_used')}</b></span>
          </button>
        )}
      </div>
    </Sheet>
  )
}
