A Release run that failed only because GitHub could not give the macOS build a runner (so nothing was published) is now re-run once by the release watchdog, instead of waiting for someone to notice. Other failures still wait for a person.
The same one retry covers an Android build whose Maven or npm downloads were refused with 429 or a 5xx.
