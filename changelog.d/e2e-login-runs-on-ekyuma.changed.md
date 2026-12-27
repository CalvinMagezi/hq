Browser tests that sign in with a saved login now run on Ekyuma, HQ's own engine, with the page's scripts
on. Ekyuma loads only from the addresses on the approval card, so an app that needs another address has to
list it in `allow`, or ask for `engine: chromium`. Tests on a phone screen still use Chromium, and so do
journeys and poor-connection tests that sign in nowhere. A computer needs its host program updated first.
