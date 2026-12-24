import { ChevronRight } from 'lucide-react'
import { useState, type ReactNode } from 'react'

interface Props {
  title: string
  /** Where it stands, on the same line. */
  note?: string
  /** Open until the person folds it; from then on it stays as they left it. */
  open: boolean
  className?: string
  children: ReactNode
}

/** A card that folds to its one title line. */
export function FoldCard({ title, note, open, className = '', children }: Props) {
  const [picked, setPicked] = useState<boolean | null>(null)
  const shown = picked ?? open
  return (
    <details className={`a-card a-fold ${className}`.trim()} open={shown}>
      <summary
        onClick={(e) => {
          e.preventDefault()
          setPicked(!shown)
        }}
      >
        <b className="a-body-b">{title}</b>
        {note && <small className="a-cap a-muted">{note}</small>}
        <ChevronRight className="a-ic sm" aria-hidden="true" />
      </summary>
      {children}
    </details>
  )
}
