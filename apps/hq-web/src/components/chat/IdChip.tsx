import { useState } from 'react'
import { t } from '~/strings'
import { shortId, splitIds } from '~/lib/idChips'

/** A long session or task id as a short chip; a tap shows the whole id, another tap hides it again. */
export function IdChip({ id }: { id: string }) {
  const [open, setOpen] = useState(false)
  const { short } = shortId(id)
  return (
    <button
      type="button"
      className="hq-id-chip"
      aria-expanded={open}
      aria-label={open ? t('id_chip_hide_label') : t('id_chip_label', { id })}
      onClick={() => setOpen(!open)}
    >
      {open ? id : short}
    </button>
  )
}

/** Plain text with its long ids drawn as chips. */
export function IdText({ text }: { text: string }) {
  return (
    <>
      {splitIds(text).map((part, i) => {
        if ('text' in part) return part.text
        return <IdChip key={i} id={part.id.full} />
      })}
    </>
  )
}
