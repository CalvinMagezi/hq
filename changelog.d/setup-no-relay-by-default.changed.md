**Setting up a computer no longer uses a public relay.** `hq bridge pair --setup` and `join --setup`
(the line the phone copies for a new Mac) used n0's public relays unless told otherwise, which went
against the phone's own no-relay default. They now use none, so no third party carries even encrypted
traffic. A phone on mobile data needs a relay you run: pass `--relay <url>`.
