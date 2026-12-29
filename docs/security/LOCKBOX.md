# The Lockbox

One place on the machine HQ runs on for the owner's API keys, tool sign-ins and website logins. HQ
uses them for the owner and for the helpers the owner allows. No model, provider or helper is ever
given a value.

Code: `crates/hq-lockbox` (the store), `crates/hq-tools/src/lockbox.rs` (the two tools),
`crates/hq-tools/src/google/` (Google), `crates/hq-tools-web/src/remote_mcp/` (other tools),
`crates/hq-web/src/lockbox_api.rs` (the owner's screen), `crates/hq-cli/src/lockbox_key.rs` (where the key
that opens it lives).

## What is in an item

A name (`notes`), what the owner calls it, the sites it may be sent to, how it is sent, and the sealed
value. Everything but the value can be read without the key, so HQ can say what it has. All of it is
bound to the seal: an item whose sites were edited on disk no longer opens.

| How it is sent | Meaning |
|---|---|
| `bearer` | `Authorization: Bearer <key>` |
| `header:<name>` | the key in a header of its own |
| `basic` | an account name and a password |
| `typed` | a website login: typed into its site, never put on a request |

## Sealing

Each item has a random key of its own (XChaCha20-Poly1305), wrapped by the machine's key. The
permissions file is sealed the same way. The machine's key is never in the Lockbox folder:

| Machine | Where the key is |
|---|---|
| Android | sealed under the Android Keystore; the app gives it to HQ on standard input at each start |
| macOS | the Keychain |
| Linux | `~/.hq/secrets/lockbox.key`, readable by its owner only |
| Windows | not supported yet: nothing can be put in |

HQ never makes a new key while sealed items exist, and the phone never replaces a key it cannot read.
A lost key means the items are entered again. The folder and its key are not part of a vault backup.

On Linux whoever can read the owner's files can open the Lockbox. Keep the disk encrypted.

## Putting a key in

Never in a chat. Three ways, and a value typed into any of them goes straight to HQ:

- the masked card HQ shows when it needs a key (`secret_request` with the target `lockbox`),
- the same card, filed by a helper or an outside agent with `lockbox_request` (below),
- Settings, Lockbox, in the web app,
- `hq lockbox add` in a terminal on the machine HQ runs on, which asks without showing what is typed.

## Using one

`lockbox` lists what there is, by name. `lockbox_call` makes one request with an item: HQ adds the key
itself, only for the item's own sites, over https, and follows no redirect. The reply has the value
taken out before anybody reads it, and counts as text from outside. A look (a GET, a search or a filter
query) runs without asking. Anything that changes something at the tool shows the owner a card first.
A GET counts as a change when its address names the deed (`/sendsms`, `?action=delete`), since some
services act on one.

While **Skip permissions** is on, a change runs without a card too, except one that pays or writes to
somebody else, judged by the site, the address and a GraphQL change's own words. Once the chat has read
text from outside, a delete waits as well (`docs/security/SKIP_PERMISSIONS.md`).

### Google

Settings, Lockbox, **Connect Google** signs HQ in with the owner's own Google Cloud client, once:

1. In the owner's Google Cloud project, switch on the APIs HQ should use (Drive, Gmail, Calendar, Docs,
   Sheets, Slides, Tasks, People), and set the consent screen to "In production". A project left in
   "Testing" ends every sign-in after seven days.
2. Under Credentials make an OAuth client of the kind "Desktop app", and paste the file Google gives into
   HQ.
3. Continue to Google and allow what it asks. The browser comes back to HQ on this machine. From
   another device it stops at an address starting `http://127.0.0.1`: copy that into HQ.

An owner who already made that client for the Google command (`gws`) on one of their computers skips 1 and
2. The page asks each paired computer whether `~/.config/gws` (or a `~/.config/gws-<name>` beside it) holds
one, says only which computer does, and offers it. On the owner's press HQ takes the client from there itself
(`host.google_client_take`), by the rule of "Travelling to another computer". Nothing on that computer
changes, the sign-in `gws` made with it is never read, no tool can start this, and no agent hears of it. Code:
`crates/hq-tools/src/google/found.rs`, `crates/hq-host/src/credential_intake/google.rs`.

What is kept is one item. HQ makes a pass from it that lasts an hour and stays in memory. The `google`
tool calls any method of those services, spelled as Google spells it, from Google's own published
descriptions, so nothing else has to be installed and it works the same on a phone.

"Read and save" lets HQ change only the files it made itself (`drive.file`), and never holds a right to
delete mail.

| Call | Asks the owner |
|---|---|
| Looking at anything | no |
| A new file, or a change to a file HQ made, where nobody else can open it | no |
| A mail draft, a task, an event in the owner's calendar with no guests | no |
| The same in a folder or file others can open | yes |
| Sending, sharing, inviting, deleting, and every method not listed in `google/care.rs` | yes |

`drive_save` (HQ's own chat only, `google/save.rs`) saves a finished document in one step: it makes a
Google Doc and a PDF from the note (Google Slides and a PDF for a deck, an Excel file for a sheet) and puts
them in "HQ documents", in a folder per company that HQ made itself. The note keeps the ids
(`drive_id`, `drive_pdf_id`, `drive_link`, `drive_saved`), so the next save is a new version behind the
same links. It goes through the same checks as `google`: a file others can open changes only on the
owner's card, which covers the files the call names and no others. A document somebody edited in Google
since the last save is not written over unless the owner says so.

HQ asks Google whether a file or folder is shared before each unasked save. What makes Google fetch an
address (a picture by link, a formula) also asks, since an address can carry text out.

While **Skip permissions** is on, only what reaches somebody else waits: sending, sharing, inviting,
forwarding, commenting. Once the chat has read text from outside, deleting for good waits too.

### GitHub

Settings, Lockbox, **GitHub** connects the owner's own account. There is nothing to type or register.
The first time, GitHub shows three pages: make the owner's private HQ App, install it (on all
repositories, or the ones picked), and sign in. After that, signing in again is one press. The browser
comes back to HQ on the machine that runs it.

What is kept is one item: the pass GitHub gave HQ to act as the owner, which HQ renews, and the App's own
key. Switching it off, shutting the Lockbox or removing it cuts HQ off. A sign-in by any account other than
the App's owner is not kept. The App stays on GitHub until the owner deletes it there.

The `github` tool makes any call of GitHub's REST or GraphQL API, on any machine, with no `gh` and no
checkout. `github_read` and `github_clone` use the same sign-in. `lockbox_call` refuses this item.

Looking at anything runs at once. **Every change asks the owner first**, whatever it is and wherever it
goes: an issue or a comment in a private repository as much as a merge or a delete. A call from outside
HQ's own chat that changes something is refused unless the owner approved that call. While **Skip
permissions** is on, only what reaches somebody else waits, and deleting for good once the chat has read
text from outside.

Code: `crates/hq-tools/src/github/connect.rs` (the browser steps) and `crates/hq-tools/src/github_user/`
(`account.rs` the item, `api_tool.rs` the tool and what asks).

### Remote MCP servers

Settings, Lockbox, **Connect a tool** connects a service that has an MCP server (Notion, Linear, Todoist
and their like). Pick it or type its address, continue, and sign in at the tool in your own browser. As
with Google, the browser comes back to HQ on this machine, and from another device you copy the address it
stopped at (`http://127.0.0.1…/connect/return`).

- What is kept is one item, for that server alone. HQ renews it before it ends, one renewal at a time
  across every HQ process on the machine, since many services end the whole sign-in when an old renewal
  key is used twice.
- HQ registers itself at the service. Where a service does not allow that, make a client there yourself and
  tick "I have a client ID for this tool".
- The server says who runs its sign-in, so those addresses are held to what the owner typed: https and
  public only, no redirect followed, S256 and the issuer checked.
- The tool gives HQ `<name>_discover` and `<name>_call`. `lockbox_call` refuses these sign-ins. In the
  owner's own chat looking and private saves run without asking, and sending, sharing and deleting show a
  card. Helpers and other callers are held to "Who may use it" below.
- Removing the item, or taking the tool out of the settings, ends HQ's use of it. Take HQ out at the
  service too: HQ does not do that for you.

A server that takes a plain key uses an item as well: `api_key: lockbox:<name>` in its settings.

## Who may use it

HQ in the owner's own chat and the owner need no permission. Everybody who comes in over MCP does: a
coding helper, an outside agent with its own key, a claude.ai connection, another of the owner's
devices. Who it is comes from what the gateway proved, never from what the call says
(`lockbox/door.rs`). Helpers of one kind on one computer count as one ("claude helpers on air").

| They ask to | What the owner sees |
|---|---|
| look, with an item they have not used | one card, then nothing until the owner takes it back |
| save something only the owner can see | one more card, of the same kind |
| send, share, change or delete, from a claude.ai connection | a card for that exact call, each time |
| the same, from a helper or an agent key | nothing: it is refused, and HQ does it in the owner's chat |

| test one of the owner's web apps, signed in (`test_browser`) | one card for that computer, those addresses and that login, then nothing for a day |

#### Levels

The owner can say it ahead of time, for each caller and each tool or key: on the sheet that connects a tool,
or later in Settings, Lockbox (`POST /api/lockbox/permissions`). `crates/hq-lockbox/src/grants.rs`,
`crates/hq-tools/src/lockbox/door/levels.rs`.

| Level | What the caller can do |
|---|---|
| Off | nothing: the tool is not in its list, and asking for it by name finds nothing |
| Look | reads and searches, with no card |
| Save | also saves what stays with the owner, with no card |
| Act | also sends, shares and deletes, with a card for that exact call each time |

- **A level the owner set wins.** With none set, the table above applies: the first use asks.
- **A level can end**: after an hour, today or 7 days (`for_secs`, a minute to 31 days; not for Off). A
  lasting level below it holds again afterwards. A lasting level that goes as far or further is dropped,
  so "Look for an hour" means the hour. A yes on a card gives a lasting permission, as the card says.
- **A connection that may only use notes and tasks can be given one tool on top** (`hq_mcp::reach`). It gets
  that tool and nothing else, and its other limits stay as they were.
- **A call past the level** is refused with words that say how the owner can raise it. A save files one card,
  "Let ChatGPT save in Todoist?". An act files none: only the owner's screen gives Act.
- **How far a level can go** depends on who it is. Only a connection can act, since only it can put a card
  for one call in front of the owner. A connection that only reads can only look. Helpers and agent keys stop
  at Save. A connection for tasks only is not listed.
- **All coding helpers share one line** ("Coding helpers"). Setting it takes away what a card once gave one
  kind of helper.
- **A website login has no level.** It is never given to an agent: HQ signs in and asks the owner.
- **What a caller reads goes to the company that runs it.** The sheet says so.
- An older HQ on another computer that cannot read a level lets nobody in on it.

How a connected tool's calls are sorted into looking, saving and acting: "Connected tools" in
`docs/security/OWNER_APPROVAL.md`. For `google`, the same three kinds come from its own list of actions; a
key from the Lockbox looks or acts, with nothing between.

A yes counts only when it is signed (`docs/security/OWNER_APPROVAL.md`), is for that item and not for a
later one of the same name, and is used up when it becomes a permission. `file` and `save_as` of the
`google` tool, which read and write the vault, work in HQ's own chat only. The owner takes a permission
back in Settings, Lockbox.

### Asking from outside

`lockbox_request` is the door for everybody who is not HQ's own chat (a helper, an outside agent with its
own key). Code: `crates/hq-tools/src/lockbox/request.rs`, `secret_intake/outside.rs`.

- The call is `items` (1 to 5 of `name`, `label`, optional `account`), `sites` (whole https origins),
  `send_as` (default `typed`, a website login) and `reason`. There is no field for a value: any other
  field is refused, so a caller cannot send one. With `account` given, the card shows it, it is stored as
  the account name, and the owner types only the password.
- Several items share one password the owner types once. That is allowed only as `typed`, with an
  `account` on every item.
- The reply is names only: `waiting`, `saved` (with the item names), `declined` or `expired`. A call waits
  about 25 seconds, then says the card waits in HQ. The same call again finds the same card and files no
  second; a no is remembered for a day, and one caller has three cards waiting at most.
- The card's title names who asks (from what the gateway proved, as `lockbox/door.rs` does) and the site.
  The body lists every item and account, says where it may be typed or sent, and says to dismiss it if
  the owner did not ask. A hostile site is the main abuse, so read the sites before you type.
- An item that is there is never replaced for a caller from outside: refused before a card is filed, and
  checked again when storing. With several items every name is checked before any is stored, and one
  stored here is taken out if a later one fails.
- The value goes only through the owner's route (`/api/secrets/fulfill`), which an API key cannot use.
  The tool shares the web server's own pending store. In a process with no web server (a stdio MCP
  server) it refuses in plain words, since nobody could answer the card.
- Stop everything cancels these cards. A decline is kept in memory: a restart forgets it.

### Moving one from a file

`lockbox_from_file` takes a login or key that already stands in a file on one of the owner's computers,
without the caller seeing it. Code: `crates/hq-tools/src/credential_move.rs`, `lockbox/door/from_file.rs`,
`crates/hq-host/src/credential_intake.rs`, and the finder `crates/hq-core/src/credential_finder.rs`.

- `look` reads one named file on that computer and answers with an id, the line, the kind, the accounts
  and a masked line. The masked line starts from nothing and adds only what it knows to be harmless.
  Emails are listed only when the file also holds a credential.
  An email is hidden when its line, or the one right above it when that holds no value, names a secret, since
  it may be the password. A password shaped like an email with no such word there cannot be told from an address.
- `take` names an id, the items, the accounts and the sites. HQ looks at the file again itself and builds
  the card from that. The card names who asks, the file and line, every account and whether the file
  lists it with the value, and the sites.
- The signed yes is for that computer, file, content, value and items. Any change asks again. The id and the
  `sha256` of a look are keyed with a secret of the host program, so they tell one state of a file from another
  and are of no use for trying guesses. A restart of the host ends them, and then HQ looks and asks again.
  The computer hands over the value only after the yes, and the yes is used up once it is stored.
- The value goes from the computer to HQ over the same link that starts agents, only when that link is
  quantum safe ("Travelling to another computer"), and straight into the Lockbox. It is in no argument, reply, card or log line. An item that is there is never replaced.
- Only ordinary text files up to 1 MB in the home folder are read. Links, hidden files and folders, and
  `Library` are refused, since programs use what is in them. The exception is a short fixed list of places
  where coding agents keep their memory, rules and skills, markdown only (`AGENT_NOTES` in
  `crates/hq-host/src/credential_intake/places.rs`). Their sign-ins, settings and transcripts stay refused.
- Taking a value does not change the file. That is `clean`, below.

### Taking it out of the file

`clean` puts `[in-hq-lockbox:<item>]` where the value stood, so whoever reads the file next knows which
item to ask HQ for. It is never part of `take` and never offered as the default.

- It has a signed card of its own, for that computer, path, content, value and item. The card says that HQ
  keeps no copy of the file, that the Lockbox is not in the vault backup and may then hold the only copy, and
  that older copies (backups, git, chats) keep the value.
- After the yes, HQ takes the value from the computer once more and compares it with what the item holds. If
  they differ nothing changes and the yes is used up, so an item cannot be used to test guesses.
- The same value goes wherever it stands as a login or key in that file. The reply says how many times the same
  characters stand elsewhere in it.
- Only notes are changed: `.md`, `.markdown` and `.txt`. A program may be reading any other file. A read-only
  file and a file with a second name (a hard link) are refused.
- A value HQ is not sure it has whole and alone is never taken out: one with marks around it (`**`, `_`, a comma,
  a tag), one that goes on behind what was read, or a private key with no end line. The card for `take` says so
  too. The same holds for every other place in the file where those characters stand.
- The new text is written in full beside the file and takes its place in one step, after one more look that the
  file is the same. It keeps the mode, group, access list and tags, or nothing is changed.

### Finding files that hold one

`sweep` goes through folders the owner names and answers with the files that hold a login or key: path, line
numbers and counts, never a value or a line of text. Only HQ's own chat has it, since the answer is a map of where
the owner's passwords are, and there only on a turn the owner typed: not when another program asks HQ something,
not in a watch, a routine or a helper of the chat. It moves and changes nothing, so it asks nothing, unless the
chat has read outside text (a web page, a mail): then the owner is asked first. A `passwords` watch
([WATCHERS](../WATCHERS.md)) looks once a day and speaks only of new ones.

- It reads what `look` may read, of the usual kinds of notes and settings files, and passes over
  `node_modules`, `target` and the like. `.env` files are named and not opened.
- A file is listed when the value looks chosen or made. A label with an ordinary word behind it, as in a
  manual, is only counted, so a password that is one plain word is counted there too.
- A file is marked when others may have the value already: it is kept in git, is a log, stands in a folder a
  service copies, or the same value stands in an agent's transcript (Claude Code, Codex), which a model's provider
  has seen. Taking the value out does not undo that. Change the password where it is used.
- A path is said without the value when the file's own name holds it.
- Files that are only in a cloud folder, and not on the computer, are counted and not fetched.
- It has about a minute. When that is not enough, or git or the transcripts could not all be asked, it says so.

## Passes

Some programs want a sign-in of their own, such as Google's `gws` command. `hq lockbox run -- gws drive
files list` runs one program with a pass: Google's own short key, narrowed to the permissions that only
look, which Google ends within the hour.

- In a helper's shell HQ is asked with the helper's own session secret, on a paired device with that
  device's key. The first time, the owner sees the card above. On the Lockbox's own machine it is the
  owner's terminal and asks nobody.
- The pass goes into that program's environment (`GOOGLE_WORKSPACE_CLI_TOKEN`, or the variable named with
  `--env`), not into its arguments. It is taken out of what the program prints through a pipe.
- It comes from a method on the MCP address (`hq/lockbox/pass`), not from a tool, so a model is never
  handed one. A helper that sets out to read its own environment could: this is a key that can only look
  and soon ends, which is why nothing stronger is ever lent.
- Saving, sending and sharing go through HQ. No pass can do them.
- Stop everything ends every new pass at once. One already out runs until its hour is over: Google can end
  only the whole sign-in early, which the owner does at myaccount.google.com, Security.

## Website logins

An account name and password for a site, which HQ types into the owner's own Chrome (`browser`) or into a
test browser (`e2e`) when they ask it to sign in. Code: `lockbox/logins.rs` and
`browser/from_lockbox.rs` in `hq-tools`, `browser/fill.rs` and `e2e_lanes/sign_in.cjs` in `hq-host`.

**Bringing them in.** Settings, Lockbox takes the file a password manager exports (Google Password
Manager, Chrome, Safari, Firefox, Bitwarden: a CSV with a site, an account name and a password), and so
does `hq lockbox import <file>`. The file goes to HQ as it is and is not kept.

- Every login that comes in is switched off until the owner switches it on.
- Banks, mobile money, payment services and the owner's Google account are left out, by the words in
  the address (`hq-lockbox/src/import.rs`). It is a net, not a wall: a bank with an unusual name comes in,
  switched off.
- Bringing in a newer file changes passwords that changed and touches nothing else.
- HQ says to delete the file and never does it itself.

**Using one.** The model names the login and the box on the page, never a value. HQ's own machine opens it
and sends it to the computer the browser is on, for that one call, over the same signed connection as
every other call. That computer checks the site again before it types, keeps nothing, and takes the value
out of whatever the page hands back.

- The first use of a login shows a card with the site, the login and each step. The yes covers that login
  for eight hours, in memory: a restart or Stop everything ends it.
- A step marked `sensitive` beside the password (it confirms a payment or a deletion) always has a card.
- In the owner's own Chrome, only from the owner's own chat, while they are there. No helper, routine or
  connected app can name one there, and `lockbox` does not list them.
- A browser test names its logins on its one card (`docs/E2E.md`). HQ's own chat uses `e2e`, a helper or an
  outside agent `test_browser`. The yes is for that tester, computer, app, list of addresses and login. It
  gives no permission for the login anywhere else, and Stop everything ends it (`lockbox/door/test_run.rs`).
- In a test, `sign_in` types the password itself, only into a password box on a site the login is for, in
  a form that sends it to that site or to one of the test's addresses. A helper or an outside agent has no
  other way to have one typed.
- A login saved on one computer with `hq browser login add` still works there. The Lockbox's comes first
  when both have the name.

**"Sign in on Chrome".** Each website login that is on has this button on the owner's Lockbox screen (web and
desktop). No model takes part (`browser/owner_sign_in.rs`). HQ finds the open tab on the login's site, or opens
one, asks the extension where the sign-in boxes are (`login_form`, which returns codes and nothing the page
wrote), and makes the same `fill_secret` call a chat would. So the same card, signed yes, eight hours, site
check and link rule apply. With Skip permissions on it asks nothing, as for HQ's own chat.

- It types nothing on a page with a new-password box or two password boxes.
- It never presses a button named like a payment or a deletion. When no button is plainly the one, the owner
  presses it.
- When a site asks for the account name first, the password goes in on the next page under the same yes.
- With more than one Chrome that could be meant, it asks which.
- Only the owner's screen can start it (`hq-web/src/lockbox_sign_in_api.rs`).

## Travelling to another computer

The Lockbox stays on one device. A website login leaves it only inside the one call that has another
computer type it, and one moved from a file arrives in the answer to one call (`host.credential_take`, or
`host.google_client_take` for the owner's Google client).
What crosses a network can be recorded today and opened years later by a quantum computer. So a login
travels only over a link such a computer cannot open:

- **A paired link** whose newest connection agreed X25519MLKEM768 (`docs/security/PAIRING.md`,
  section 2). The bridge records what each connection agreed on the peer, before anything is sent.
- **ssh** held to OpenSSH's post-quantum key exchanges (`mlkem768x25519-sha256` or
  `sntrup761x25519-sha512`), on a connection of its own.

Anything else is refused: a paired device whose HQ is older, an address on a tunnel or a private
network (this process cannot see what keys carry it), an ssh too old on either side. HQ says which
computer needs the update, before the owner's card where there is one and again before the login is
opened. `NativeBackend::call_within` holds every call that carries `lent_logins`, and
those two, to the same rule, so a new caller cannot forget it (`crates/hq-tools/src/agent_host/native/private_link.rs`). A computer typing
a login into its own browser sends it nowhere and is not asked.

A pass is not held to this: it ends within the hour, so a recording opened years later holds nothing.
The sealing above uses 256-bit shared keys, which a quantum computer does not open.

If an item ever has to be copied to another device, it is wrapped with X25519 and ML-KEM together from
the first version, and only on a link that passes the rule above.

## The record

Every use, and every refusal, is one line with the time, who, which item and what for. A value is never
in it. Without that line the item is not opened.

- **What for** says what was done in plain words. A send names who it goes to ("Send an email to
  amy@example.com"). What was in it is never written: no subject, body or file.
- **With your yes** marks a call the owner approved on a card.
- **Refused** says why: more than the owner allows, the owner shut it out, the owner said no, or it needs
  a yes each time. One caller that keeps trying is written once per thing every 10 minutes, and 20 times
  at most in that time, so it cannot push everything else off the screen.
- **A call that ended in an error** gets a second line. The screen folds the two into one, and folds a
  call made over and over into one line with a count.

## Stopping one agent

"Stop {agent}" in Settings, Lockbox sets every tool and key to Off for it, and takes back the cards it
had waiting, approvals included. A level set on one item takes back the cards that asked for it. While an
agent is Off for everything, a tool or key connected next starts Off for it too.

## Shutting it

**Stop everything** shuts the Lockbox, and so does the button in Settings or `hq lockbox shut`. It needs
no key and no network. Only the owner opens it again. While it is shut nothing is used, and no single item
goes in, not even one the owner had already said yes to.

## Text sent between devices

`sent/` in the Lockbox folder holds text the owner or an agent sent to the owner's devices
(`docs/SEND_TO_DEVICES.md`). It borrows the sealing, the record and Stop everything, and nothing else:
it is not an item, no permission opens it, and it is the one thing here that is meant to be read back,
by the owner's own page only. Do not let an item's value into it.

## Rules for code that touches it

- `Lockbox::open` is the only way to a value (`open_approved` for one call the owner has just approved, in
  `lockbox/door.rs` and `lockbox/door/test_run.rs` alone). Do not add a tool, route or command that returns one. `google/lend.rs` is the
  one exception, and gives only a pass that looks.
- Put the value on the request at the last moment, and pass what came back through `Secret::scrub`.
- Never put a value in an error, a log line, a process argument or a file.
- `crates/hq-web/tests/lockbox_stays_with_the_owner.rs` holds the owner's routes to the owner. A new route
  belongs there.
