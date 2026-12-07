**A paired computer finds the phone again after a Wi-Fi change.** The phone's default relay is n0's public
relays again. With no relay, the phone could only be reached at the address it had when it paired, so
every network change or app restart left a computer unable to find it. The pairing page's relay row
now offers the default, direct only (`none`) or your own relay, and says what each costs: n0 carries
only encrypted traffic but can see IP addresses and timing.
A computer set up from the phone with `hq bridge pair --setup` uses n0's public relays again too, so both sides agree.
