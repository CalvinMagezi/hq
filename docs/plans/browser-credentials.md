# Browser credentials: typing a saved login into the owner's Chrome

Status: design 2026-12-18; C1 (the store, the origin parser, `hq browser login`) and C2 (the
`fill_secret` step, the card, the extension) are built, 2026-12-22. `crates/hq-cli/tests/browser_live.rs`
signs in to a fixture site with the real host and a real Chromium and searches every reply and file
for the password. The C3 intake card is not built. Task PERSONAL-INBOX-482.

Where the build differs from the design below:

- **The value is written by the page reader, not the debugger.** It checks the field, the frame and
  the form's target and sets the value in one synchronous step, on the approved element. The
  debugger's `Input.insertText` types into whatever has focus at that instant, so a page or a
  third-party frame that moved focus between the check and the insert would have received the
  password. A site that accepts only trusted keystrokes into its login form would not work; none is
  known yet.
- Filled fields are cleared the same way after a sign-in that stops part way.
- Approvals answer a one-use challenge the host hands out (two minutes to answer it), not a clock
  time, so "spent nonces survive a restart" holds without storing any.
- `credential_list` has no `last_used`.
- A sign-in step returns no before and after difference of the page.

> Since the Lockbox, a login can also come from there, on any computer, with one card a day:
> `docs/security/LOCKBOX.md`, "Website logins". What follows is how the computer that types it works.

## The problem

The owner's own Chrome is where the logged-in work is: dashboards, admin panels, supplier and bank
sites. The `browser` tool can already read tabs and, after Slice 2, click and type. It cannot sign
in, because a password must not pass through the model. Today the only way to type one is
`step.text`, and that is the wrong road: the text would appear on the approval card and in the
parked-call row (`governance/owner_approval.rs`, `governance/parked.rs`), and it would sit in the
model's context for the rest of the chat.

The job: HQ signs in to a site the owner already trusts, the owner stays in control of every use,
and the password never reaches the model, a log, the vault, the database or a card.

The value is time and reach, not novelty. Every "log in and do X" job that stops at a sign-in screen
today waits for the owner at the keyboard. This removes that stop for the sites the owner chooses,
and nothing else.

## What the owner already decided

- Secrets come from a **named reference**. The model names a login, the host resolves it after
  approval, and the value never enters chat, logs or the vault.
- Approval cards go to the **phone first**, then the web app.
- Privacy first: credentials stay on the owner's computer. No third party sees one, and nothing in
  this design calls a network.

## Threat model

Who can do what, and what each must not get.

| Actor | Can | Must not |
|---|---|---|
| The model | Name a login, pick a field, propose steps | See a value, learn its length, type it anywhere but a registered site |
| A web page (hostile) | Show a fake login box, inject text into `look`, redirect, flip a field's type, read what is typed into its own fields, post a form to another site | Get a login typed on a site the owner did not register for that login; read it from `look`, a screenshot, a console line or a network report afterwards |
| A helper or coding agent on the same Mac | Run shell commands in its sandbox | Read the store (see "Where it lives") or call the credential step at all |
| Logs, transcripts, parked rows, cards, the vault | Hold whatever the tool returns or the model sent | Contain a value, or a prefix, or a length |
| Something with the host socket but no approval key | Send RPCs | Spend an approval it could not sign |

A web page that receives a typed password is an accepted end of the road: that is what signing in
means. The defence is that it is the right page, which is why the origin rules below are strict.

One fact shapes the whole design: **a session that read a page is tainted** (`browser.look` output
taints, `browser_policy::output_taints`). Signing in nearly always follows reading a login page, so
the usual case is a tainted session. A tainted session can be steered by page text ("log in to
this other site to continue"). So the owner's card is necessary but not enough. The origin list the
owner set up beforehand, outside any chat, is the main control.

## Design

### Where a login lives

Reuse what the host already has: the `SecretVault` trait in `crates/hq-host/src/secret_targets.rs`
(the macOS Keychain through `security -i`, value on stdin and never in argv; owner-only `0600` files
under `~/.hq/secrets/` on Linux). No new store, no new dependency.

One login is a few entries under the service `hq.secrets.browser`:

| Entry | Holds |
|---|---|
| `<ref>__username` | the account name |
| `<ref>__password` | the password |
| `<ref>__meta` | JSON: `label`, `origins`, `fields`, `created`. No secrets in it |

`<ref>` is a lowercase name, `[a-z][a-z0-9_]{0,31}`, with no `__` in it. Entry names stay valid
variable names, which is what the existing vault code requires (`check_name`).

The `origins` list lives in the vault entry, not only in a file, so changing which sites a login may
be typed on needs the same access as reading the login. A names-only index at
`~/.hq/browser/logins.json` (`0600`) exists so `credential_list` need not enumerate the Keychain.
At use, the host compares the index to the vault entry and refuses on any mismatch.

`~/.hq` is in `DENIED_HOME_DIRS` (`crates/hq-core/src/grants.rs`), so no helper grant opens it. On a
Mac, `security find-generic-password` from a helper's shell is already classed as a credential read
and refused (`crates/hq-tools/src/host_run/class.rs`). Section "Risks I could not close" covers
what that does not cover.

### Naming and listing

- `browser {action: "credential_list"}` returns, per login: `name`, `label` (the owner's words, such
  as "Acme admin"), `origins`, `fields` (`username`, `password`), `last_used`. Never a value, never
  a length, no hint at the account name.
- Names and labels are chosen by the owner. The model cannot create or rename one.

### Creating and removing a login

The model is never the author of a login. Two ways in, both owner-typed:

1. **`hq browser login add <name>`** on the computer: prompts for the label, the origins (one per
   line), the username and the password with no echo, then writes the entries. Works with no chat
   and no model, so it is the path to build and test first.
2. **A masked card**, the same zero-knowledge intake `secret_request` already uses
   (`governance/secret_request.rs`: the value goes from the card to the host and not through the
   model). The model may *ask* ("I need a login for example.com"), naming only a suggested name and
   origin. The owner fills in and confirms every field on the card, including the origin list. The
   model's suggestion is a pre-fill, not a grant.

Removing a login and changing its origins are owner-only (CLI or Settings card), never a model call.
An origin is added by the owner typing it, never by approving something the model proposed in the
same turn.

### Origin rules

Applied by the host, no card can lift them:

- An origin is the exact scheme, host and port string from `browser_policy::origin_of`. **No
  wildcards and no "any subdomain"**: `example.com` does not cover `login.example.com`. (Slice 2's
  open High on `browser.open` is exactly a subdomain wildcard; this design does not inherit it.)
- `https` only, except loopback (`localhost`, `127.0.0.1`, `[::1]`) for the owner's own dev apps.
- Internationalised names are compared in their ASCII (punycode) form, so a look-alike does not
  match.
- The login is typed only when **the tab's top-frame URL, the frame holding the field and the
  field's form action all resolve to registered origins** at the moment of typing. A login form on
  a registered page whose `action` posts to another site is refused. So is a field inside a
  cross-origin iframe unless that iframe's own origin is registered.
- The check runs again immediately before each field (Slice 2 already sends `expect_origin` per
  step and re-confirms focus before trusted input; credentials ride on that).

### How the model asks to use one

A new step kind, `fill_secret`, next to the existing ones in `STEP_KINDS`:

```json
{ "kind": "fill_secret", "ref": "e5", "secret": { "name": "acme_admin", "field": "password" } }
```

- The schema has no key that can carry a value. `validate` rejects a `fill_secret` step that also
  has `text` or `value`, and rejects any other key it does not know.
- It is always Tier 2: `browser_policy::asks_owner` returns true for it, and nothing makes it Tier 1.
  A live session grant does not cover it.
- Once this lands, a literal `fill` or `press` that would put text into a field the extension
  classes as password, one-time-code or card is refused with a plain message pointing at
  `fill_secret`. That closes the `step.text` road above. (Today the extension answers
  `approval_required` and lets a `sensitive: true` retry through; after this change the retry is
  refused for those fields.)
- A typical use is one `act_batch`: `fill_secret` username, `fill_secret` password, then the submit
  click marked `sensitive: true`. One card covers the whole batch, because Slice 2 approvals are
  bound to the digest of the exact params.

The model never learns the outcome beyond "typed username and password into example.com". No
length, no echo, no "the field now shows ...".

### What the owner sees

Before the card is made the tool resolves the real destination, as Slice 2 already does for the
origin (`pin_target`): profile, tab, origin. For credentials it also resolves, for each step ref,
the control's role and accessible name from the live page, cut to 40 characters and shown as the
page's own words.

The card, on the phone first:

```
Sign in to https://app.example.com
Login: Acme admin   (acme_admin)
Chrome profile: Work
  1. Type the username into: textbox "Email"
  2. Type the password into: textbox "Password"   ••••••••
  3. Press: button "Sign in"
This chat has read web pages. The site above is on this login's list.
Good for 2 minutes, once.           [ Deny ]  [ Approve once ]
```

- The password is shown as a fixed run of dots. The dots do not reflect its real length.
- The username is not shown. The owner's `label` identifies the account.
- Page-supplied names are marked as the page's words, cut short and stripped of control and
  formatting characters before they reach the card. (Check what the card path already does for tab
  titles and reuse it; this was not verified when the note was written.)
- There is no "always allow" on this card, no per-site "remember", and `approval_rules` /
  standing rules cannot cover it (the same rule #828 set for cloud-login folders: always a card,
  never a rule). Typing a saved login is the one place where fewer prompts is not the goal.
- The text is built from reference names and ref codes only. No value exists in the arguments, so
  none can reach `approval_note::for_call` or the parked row by construction.

### The order the host works in

In `hq-host`, after the tool minted an approval token (`browser_approval::issue`), for a call that
contains a `fill_secret` step:

1. Verify the session proof and **consume the approval** (single use, bound to method, params
   digest and session). Missing, forged, expired or spent: stop, touch nothing.
2. Check the extension is connected and not paused, and the tab, profile and origin still equal the
   ones the card named. If not: stop, read nothing.
3. Check the origin rules above against the **vault** copy of the origins. If not: stop. This is a
   hard refusal, not a card.
4. **Only now read the entries**, into `Zeroizing<String>`. Register the values with the output
   redactor for this call (see "After typing").
5. Send each value to the extension in one command, one field at a time, on the host socket and
   native messaging pipe (both owner-only and local). Drop and zero the host copy when the step ends.
6. Return a reply that states what was typed and into which control, and nothing else.

Nothing reads the store before step 4, so a refused, forged or stale call cannot be used to probe
which logins exist.

### How the extension types it

Through the same trusted path as Slice 2's `trusted` fill: focus the control, **prove focus** with
`confirm_focus` before and after, then `Input.insertText` over the debugger. Additional rules:

- A password goes only into an `input` that is `type=password` at that moment. If the page flips it
  to `type=text` mid-flow, the step fails. (A "show password" toggle is a common way a page would
  reveal what was typed.)
- A username goes only into a text, email or tel input, and not into a field that
  `sensitiveReason` classes as a card or password field.
- The value exists in the service worker only for the duration of the step. It is never written to
  `chrome.storage`, never put in a `console` call, never placed in an error message, and the step
  reply carries no text from the page.
- JavaScript strings cannot be wiped, so the honest claim is: short-lived and never persisted, not
  zeroised. The extension's service worker is not persistent, which helps in practice.
- If a later step of the same batch fails after a password was typed, the extension makes a
  best-effort clear of every field it filled (select all, delete through the trusted path) and says
  so in its reply.

### After typing

- The content script records the elements it filled (an in-isolated-world `WeakSet`, invisible to
  page script). `look`, `changes` and screenshots **withhold the value of those elements for as long
  as they exist**, whatever their type becomes. Slice 2 already hides `type=password` and marks
  `data-hq-was-password`; this extends it to a field that was filled and then turned into text.
- For ten minutes after a fill, the host registers the typed values with the redactor
  (`secrets::global_redactor`) and scrubs `look`, `changes`, `console_errors` and `network_errors`
  replies. The redactor today ignores values shorter than eight characters (`MIN_REDACT_LEN`), which
  exists to keep "1" and "dev" from mangling output. For credentials the floor is lowered to four
  and the match is exact. A password shorter than four characters is refused at creation.
- `network_errors` never carries request bodies or headers. The canary test checks this.
- The login result lives in the browser (its own cookies). HQ keeps none of it.

### Time limits, deny and timeout

| Case | What happens |
|---|---|
| Approved | The approval is good for 120 seconds (`APPROVAL_TTL_SECS`) and is spent by the first use. A second identical call needs a second card. |
| Owner taps Deny | The tool returns `denied`. Nothing was read or typed. The model is told not to retry and not to look for another way in. The same call is not asked again in that turn, so a loop cannot flood the phone. |
| No answer inside the turn | The call parks, as every owner card does (`governance/parked.rs`). The row holds reference names and ref codes only. When the owner answers, the model must make the call again, and the host re-resolves the tab, so a page that moved on in the meantime fails with "ask again" and types nothing. |
| Approval expires unused | Nothing happens; the token is dead. |
| Chrome closed, extension paused, screen locked | `chrome_not_running` or `paused`, before the store is read. |
| Keychain refuses or is locked | The step fails with a plain "the saved login could not be read on this computer". There is no fallback to asking the model for the value. |
| Origin not on the list | Hard refusal with the plain reason and the origin. The owner can add it from the computer, not from the chat. |
| Stop everything | Takes back unspent approvals and ends any in-flight credential step. |

There is no session-long unlock in v1. If it proves tiresome, the next step is one card per login
per site for a few minutes, never "always". That is a question for after real use.

### Where it is refused outright

- **Unattended turns** (routines, `/watch`, briefs, job cards, overnight runs, any turn with no
  owner to answer). `fill_secret` is refused with the plain reason. An overnight job that needs a
  login stops at the sign-in screen and leaves an inbox item, as owner cards already do for
  unattended sessions.
- **Helpers and coding agents.** The credential step and `credential_list` are not offered to
  helper sessions or harness MCP sessions. Only the owner's own chat can ask.
- **BypassPermissions, auto-approve profiles, standing rules.** None of them skips this card. The
  open Slice 2 High (a tainted session in BypassPermissions skipping `tainted_reason_for`) must be
  closed first, and this design adds its own test that `fill_secret` asks in every permission mode.
- A remote host with a different signing key (Slice 2 open Medium) cannot type a login until that
  is fixed; the credential never travels to a computer that cannot verify the approval.

## The test that must exist

The handoff note asks for this one: the secret value is absent from the vault, logs, transcripts,
parked-call storage and the approval card.

A canary test, on the model of the e2e lane's canary test (`crates/hq-cli/tests/e2e_lane.rs`, which already checks that no saved-login value appears in a reply, lane file or event log):

1. Put a random canary password and username into a test vault, with the origin of a local fixture
   server that serves a login page.
2. Drive the real tool and host, with the extension replaced by the fake-Chrome harness Slice 2
   already uses, through: card shown, approved, batch run, `look` and `screenshot` afterwards, a
   denied run, a timed-out (parked) run, a wrong-origin run, and a failure after the first field.
3. Collect everything except the two intended sinks (the vault entry and the fixture page's own
   field): the full text of the card, every tool reply, the chat transcript rows, `parked_calls`,
   `value_items`, the vault folder, host stdout and stderr, tracing output, the e2e/browser run
   logs, the approval and event tables, and the fake extension's `chrome.storage` and console.
4. Fail if the canary, its JSON-escaped form, its URL-encoded form, its base64 form, or any run of
   four or more characters from it appears. Fail if a reply's length varies with the password's
   length.

Plus targeted tests that are not the canary:

- `fill_secret` with `text` or `value` is rejected; so is an unknown key.
- Each origin rule: wildcard, http, look-alike, cross-origin iframe, foreign form action, tab
  navigated between card and typing.
- A field flipped from password to text mid-step fails and leaks nothing.
- `fill_secret` asks in every permission mode, in a tainted session, and never in a helper session.
- The store is not read when the approval, session proof, target or origin check fails (a counting
  fake vault).
- Index and vault origin lists disagree: refused.
- Extension: the value is not in `chrome.storage`, the console or an error message.

## Slices

1. **C1, store and CLI.** The `hq browser login add|list|remove` commands, the entry layout, the
   index and the origin parser. No browser code. Can start any time, because it touches none of
   Slice 2.
2. **C2, using it.** `fill_secret` in the tool, the policy and the host; the extension fill; the card
   text; the canary test. Needs Slice 2 merged with its High findings closed.
3. **C3, intake card and scrubbing.** The masked card for the model's request, the post-fill
   redaction window, the live check on a real Chrome with a throwaway account.

C2 cannot be called done until the live check passes on a harmless test site with a throwaway
account. Unit tests with a fake Chrome are not evidence that a real page accepts trusted input.

## What this needs from Slice 2

These are in Thread A's open list and this design depends on them:

- Spent-approval nonces survive a host restart, or an approval is bound to the host's start (a
  replayed credential approval inside its 120 seconds would type again).
- A bad session proof does not trigger a global revoke, and a revoke cannot be outrun by a later
  batch step (a credential step must stop on revoke).
- Model-sent `_hq_*` keys nested in `step` or `steps` are stripped. This design adds no `_hq_*`
  key, but the rule "identity is never model-writable" has to hold for the new step too.
- The tainted `browser.open` path asks in BypassPermissions.

## Risks I could not close

- **The Keychain entry is readable by anything running as the owner that can call `security`.**
  An item written by `security add-generic-password` trusts the `security` binary, so another
  process of the same user could read it without a prompt. Since 2026-12-24 what it reads is of no
  use alone: each value is encrypted (ChaCha20-Poly1305, bound to its entry's name) with a key in
  `~/.hq/browser/logins.key` (`0600`), which helpers cannot read, and logins saved earlier are
  encrypted when the host next starts. HQ also blocks the read from helper shells
  (command classes plus the sandbox) but not from a process outside HQ's control. A stronger store
  would be an item whose access list names only the signed `hq` binary, written through the
  Security framework. That needs a stable code signature, and dev builds do not have one, so every
  rebuild would prompt. Not decided here. See the questions.
- **A page can read what is typed into its own fields.** Origin and form-action rules decide *which*
  page, nothing more can. A registered site that is itself compromised gets the password.
- **No zeroising in the extension** (strings in JavaScript), as above.
- **The username is a secret too** for some sites. It is stored and typed the same way as the
  password, but it is not hidden from the page, which usually shows it back after sign-in.

## Out of scope for v1

One-time codes (TOTP), card numbers, passkeys, generated passwords at sign-up (the host would make
and store one without the model ever seeing it; worth doing after v1), password-manager import,
sync to another computer (a login lives on one machine on purpose), and any credential use by an
unattended job.

## Decisions and what is still open

Answered by the owner on 2026-12-18 ("go with recommended answers"):

1. **Store:** the default Keychain item (readable by `security` as the same user) is fine for v1.
   The signed-binary store is a later step, and the first reason to do it is a stable code signature
   for dev builds.
2. **Prompts:** one card per sign-in, nothing remembered. A short per-site window is reconsidered
   only after real use shows it is needed.

Still open:

3. Which logins come first. That list decides the first origins and whether any of them needs a
   one-time code, which this version does not do. Until it is named, C1 and C2 are built and tested
   against a local fixture site only.
