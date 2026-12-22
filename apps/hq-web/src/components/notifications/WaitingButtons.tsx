import type { WaitingButton, WaitingCall } from '~/lib/waiting'

const LOOK = { primary: 'a-btn', secondary: 'a-btn secondary', danger: 'a-btn danger' } as const

/** The buttons HQ named for something that waits, in its order and words. */
export function WaitingButtons({ buttons, disabled, onCall }: { buttons: WaitingButton[]; disabled: boolean; onCall: (call: WaitingCall) => void }) {
  return (
    <div className="a-card-actions">
      {buttons.map((b) => (
        <button key={b.label} type="button" className={LOOK[b.tone]} disabled={disabled} onClick={() => onCall(b.call)}>
          {b.label}
        </button>
      ))}
    </div>
  )
}
