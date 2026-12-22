**See and limit what leaves HQ.** `hq egress` (and the `egress_report` tool) shows model calls per
provider and which notes went to which provider or outside agent. New `egress.rules` keep a folder
from providers you did not name, for example `Finances = copilot`: a read is refused or the note is
cut from the result, with the reason. No rule is set by default. The shell and helpers reading
files directly are not covered; see `docs/security/EGRESS.md`.
