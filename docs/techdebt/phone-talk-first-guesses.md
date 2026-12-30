# The phone's talk runs on waits and guesses no real phone has confirmed

**Reason skipped:** it was built and tried on a computer with the phone's own models and recorded speech; a real phone has to give the numbers.
**Date:** 2026-12-27
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/talk/TalkTiming.kt`, `PhononVoice.kt`, `TalkSherpa.kt`, `TalkSound.kt`
**Remove when:** talks on the owner's phones have shown the waits and each point below is settled.

- **End of a turn.** The Mac has a small model that hears whether a sentence is finished. The phone
  goes by the words (`TalkTiming.quietAfter`): a short quiet after a finished sentence, a long one
  after "about the". That model would cost another download and time on two threads.
- **How fast the voice is.** `TalkLead` keeps part of a line back by the pace measured on the phone,
  and below `ENOUGH` the voice from before (`SupertonicVoice`) speaks where it is still installed.
  The numbers come from a computer. Once a phone has shown that Phonon keeps up, the older voice goes:
  `SupertonicVoice`, `TalkCare`, `TalkParts.older` and `talk_phone_voice_older`. Two threads is a
  guess for a phone with two fast cores.
- **Earbuds.** Android gives Bluetooth earbuds and speakers the same type, so `TalkSound.inEars`
  goes by the name. An unknown name counts as a speaker, so its owner cannot cut in by voice.
- **Echo.** The phone does not listen while its own speaker is on, and for `echoMs` after.
