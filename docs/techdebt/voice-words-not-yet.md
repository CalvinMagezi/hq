# Misheard names: hotwords, word pairs and HQ Keys are not done

**Reason skipped:** hotwords need a real-time-factor measurement on the A32 before they may be switched on, and the other two are not needed for the first offers.
**Date:** 2026-12-22
**Where:** `apps/android/app/src/main/kotlin/example/hq/spike/voice/Ears.kt`, `apps/android/lexicon/`, `apps/android/keys/`
**Remove when:** all three below are done or dropped.

1. Hotwords: bias the recogniser towards the owner's names (`decodingMethod = "modified_beam_search"` and a hotwords list in
   sherpa-onnx), behind a switch that ships off. Measure decoding speed on the A32 first.
2. Word pairs: offers are found by sound and spelling only. A small table of which words the owner puts next to each other would
   rank them better.
3. HQ Keys is a separate app and cannot read the words HQ has learned (both start from the same `WordList`). Sharing them needs a way for one app to hand them to the other.
