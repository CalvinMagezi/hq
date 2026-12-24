**Finished work is no longer parked because nobody could take the next step.** When a helper's work was
ready and no agent had room for its review or its fix, or the computer was asleep, HQ blocked the task
and asked for you. It now waits and starts the step by itself, for up to a day, and says so once. A push
to a computer that is asleep waits the same way instead of giving up after 50 minutes, a review that
finishes while the computer is out of reach is kept, and a CI fix nobody could start does not use up one
of its two rounds.

**A waiting push no longer keeps HQ busy.** While an approved push waited for you, HQ looked at it again
without a pause. It now rests until the next look is due.
