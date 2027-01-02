**Being in your Kibiina circle is no longer reported as being backed up.** For each computer HQ
now says whether anything is copied at all, whether it arrived, whether it was read back and whether
your recovery words were tried, and says "unknown" where it cannot tell. `hq backup pull --circle`
fails when the copy did not leave the computer, where it used to say your circle had it. Needs a
Kibiina built with `status --json --probe`; with an older one HQ says it cannot tell.
