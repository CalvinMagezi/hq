# The Lockbox

One place on the machine HQ runs on for the owner's API keys, tool sign-ins and website logins. HQ
uses them for the owner and for the helpers the owner allows. No model, provider or helper is ever
given a value.

Code: `crates/hq-lockbox` (the store), `crates/hq-tools/src/lockbox.rs` (the two tools),
`crates/hq-tools/src/google/` (Google), `crates/hq-web/src/lockbox_api.rs` (the owner's screen), `crates/hq-cli/src/lockbox_key.rs` (where the
key that opens it lives).

## What is in an item

A name (`notes`), what the owner calls it, the sites it may be sent to, how it is sent, and the sealed
value. Everything but the value can be read without the key, so HQ can say what it has. All of it is
bound to the seal: an item whose sites were edited on disk no longer opens.

| How it is sent | Meaning |
|---|---|
| `bearer` | `Authorization: Bearer <key>` |
| `header:<name>` | the key in a header of its own |
| `basic` | an account name and a password |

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
- Settings, Lockbox, in the web app,
- `hq lockbox add` in a terminal on the machine HQ runs on, which asks without showing what is typed.

## Using one

`lockbox` lists what there is, by name. `lockbox_call` makes one request with an item: HQ adds the key
itself, only for the item's own sites, over https, and follows no redirect. The reply has the value
taken out before anybody reads it, and counts as text from outside. A look (a GET, a search or a filter
query) runs without asking. Anything that changes something at the tool shows the owner a card first.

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

HQ asks Google whether a file or folder is shared before each unasked save. What makes Google fetch an
address (a picture by link, a formula) also asks, since an address can carry text out.

While **Skip permissions** is on, only what reaches somebody else waits: sending, sharing, inviting,
forwarding, commenting. Once the chat has read text from outside, deleting for good waits too.

### Remote MCP servers

A remote MCP server can use an item too: `api_key: lockbox:<name>` in its settings.

HQ itself and the owner need no permission. A helper or another device does: who, which item, reading
or changing, and until when. The owner takes one back in Settings.

## The record

Every use, and every refusal, is one line with the time, who, which item and what for. A value is never
in it. Without that line the item is not opened.

## Shutting it

**Stop everything** shuts the Lockbox, and so does the button in Settings or `hq lockbox shut`. It needs
no key and no network. Only the owner opens it again.

## Rules for code that touches it

- `Lockbox::open` is the only way to a value. Do not add a tool, route or command that returns one.
- Put the value on the request at the last moment, and pass what came back through `Secret::scrub`.
- Never put a value in an error, a log line, a process argument or a file.
- `crates/hq-web/tests/lockbox_stays_with_the_owner.rs` holds the owner's routes to the owner. A new route
  belongs there.
