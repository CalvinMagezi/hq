---
audience: owner
order: 90
summary: "Connect HQ to claude.ai so Claude can read and write your Vault."
updated: 2026-11-19
---

# Connecting HQ to claude.ai

HQ can be added to claude.ai (web, Desktop and mobile) and to Claude Code as a custom connector.
A Claude conversation then reaches the same gateway tools every other MCP client gets,
with an access level you choose when you approve it: `hq_discover` to find a tool, `hq_read` to
run one that only reads (listed with `readOnlyHint`, so clients that honour it do not ask), and
`hq_write` to run any tool the access level reaches. `hq_call` still works as before and runs
anything `hq_write` does. `hq_read` refuses a tool that could change something, so the hint is
kept by the server and not taken on trust. A read-only access level is not offered `hq_write`. It
is off by default. Design, threat model and test notes: `docs/plans/claude-connector.md`.

## What you need

- A Claude plan with custom connectors (Pro, Max, Team or Enterprise).
- HQ reachable from Anthropic's servers over public HTTPS. Connector traffic comes from
  Anthropic's network, not your browser, so a tailnet-only HQ cannot be added on its own. Either
  something in front of HQ ends TLS for it (Caddy, a tunnel, Tailscale Funnel), or HQ ends TLS
  itself behind a forwarder that passes the encrypted bytes through (see "HQ ends TLS itself").
- `web_auth_token` set, and a browser where you are signed in to HQ's web app: you approve each
  connection there.

## Set it up

1. **Choose the origins.**
   - `public_url`: the https origin Claude's servers reach, for example `https://hq.example.com`.
     Claude gets `https://hq.example.com/mcp` as the connector URL.
   - `authorize_url` (recommended): a private https origin for the consent page, such as your
     tailnet name (`https://hq.example.ts.net`). Your browser can load it; the internet cannot.
     HQ answers its sign-in page only on this origin, so nobody outside can see when a
     connection window is open or fill it with requests. A browser on the same device as HQ
     can use plain `http://127.0.0.1:<port>`, `http://[::1]:<port>` or `http://localhost:<port>`
     instead: the only plain-http origins accepted, since the connection never leaves the device
     (the request cookie then drops its `Secure` attribute, which WebKit refuses over http).
     Prefer `127.0.0.1`: `localhost` can resolve to `::1`, where another user of the machine
     may be listening. HQ answers `/oauth/authorize` on such an origin only for a request that
     carries no reverse-proxy header (`Forwarded`, `X-Forwarded-For`, `X-Forwarded-Host`,
     `X-Real-IP`), so a proxy on the same machine that rewrites `Host` to this address does not
     open it. Whether claude.ai sends your browser to such an address is an open test; the runbook is
     `docs/plans/native-bridge/w6-claude-run.md`.
2. **Configure HQ** (`~/.hq/config.yaml` or `/opt/hq/config.yaml`) and restart it:

   ```yaml
   mcp_connector:
     enabled: true
     public_url: https://hq.example.com
     authorize_url: https://hq.example.ts.net
     default_scope: read_only        # preselected on the consent page: read_only | tasks | notes | full
   ```

   If the connector cannot start (no web token, a URL that is not a bare origin, or
   `profile: lite`), HQ logs why and leaves it off. `hq connector status` shows the reason.
3. **Publish only the machine endpoints**: `/mcp`, `/oauth/start` (forwards the browser to a loopback consent page), `/oauth/token`, `/oauth/revoke` and the three
   `/.well-known/oauth-*` documents. `deploy/Caddyfile.connector` does this with Caddy and also
   limits those paths to Anthropic's address range (defence in depth; the range can change). The
   web app, `/api` and `/ws` stay private. A Cloudflare Tunnel with the same path rules works on
   a machine with no public address; behind Cloudflare, filter on `Cf-Connecting-Ip` in a WAF
   rule rather than Caddy's `remote_ip`.
4. **Coding agents Claude starts** run in the HQ folder of the machine they run on
   (`~/Documents/HQ`, the same place HQ starts a session given no folder), on every host,
   with no setup. To let Claude use other project folders too, list them:

   ```yaml
   agent_host:
     handoff_cwd_allow: [/srv/projects]
   ```

   A folder outside the HQ folder and that list is not refused outright: HQ asks you to approve
   it (chat, web inbox, push) and Claude starts the session once you do. An approved folder stays
   allowed on that host until you revoke it (see "Folders the owner approves" in
   `docs/AGENT_SESSIONS.md`).

### HQ ends TLS itself

The other way to be reachable: HQ keeps the certificate and ends TLS on the connector's own name,
and a public forwarder (`hq edge`) in front only passes encrypted bytes to the device. No
certificate or key is ever on the forwarder, and nothing else is published: the web app, `/api`
and `/ws` are not served on this origin at all.

```yaml
mcp_connector:
  enabled: true
  public_url: https://phone.edge.example.com
  authorize_url: https://hq.example.ts.net   # required with this option
  tls:
    enabled: true
    agree_to_ca_terms: true            # accepts the CA's subscriber agreement for you
    acme_directory: letsencrypt        # or letsencrypt-staging while testing
    door_listen: null                  # optional: where the bridge hands the edge's streams to HQ
```

- `public_url` must be a domain name the forwarder routes to this device; HQ gets a certificate
  for it from the ACME CA (Let's Encrypt by default) over the same connection, and renews it two
  thirds of the way through its life.
- `authorize_url` is required here: the consent page is never served on this origin, so it must
  be on a private one.
- Off by default; not available under `profile: lite`. With `tls.enabled`, `hq start` and `hq web`
  open the door's listener (`door_listen`) and keep the certificate fresh. By default it is a unix
  socket, `<vault>/_data/connector_door/door.sock`, in a directory only your user can enter (an
  absolute path in `door_listen` names another; a loopback `ip:port` is allowed as an opt-in, but
  another user or app on the machine could bind the port first and take the forwarded
  connections, including the CA's validation of the certificate, so use it only on a machine with
  one user). It is on whenever TLS is, not only while a connection window is armed: Claude's calls
  and token refreshes for an existing grant must work at any time, and the window guards
  `/oauth/authorize` alone. A bind that fails (a wrong directory mode, something else at the path)
  is reported and tried again every few seconds. The bridge (`hq bridge serve` or `run`) pipes
  the registered edge's streams to that socket; register the device with the edge first
  (`hq bridge register <link>`, `docs/PAIRING.md`). The consent origin (`authorize_url`) for a
  device with no private https name can be its own loopback address (see step 1 above);
  `docs/plans/native-bridge/w6-claude-run.md` is the run that tests it against a real claude.ai
  account. Until that passes, a private https name (a tailnet name, Caddy or a tunnel) is the
  tested choice.
- The CA limits how many certificates one domain may get a week; a rate-limited first order waits
  and says when it will try again. Keep the saved certificate: it is in `_data/connector_tls/`.
- Details, the checks on every request, and what the forwarder must hand over:
  `docs/security/CONNECTOR_TLS.md`.

### On a phone, step by step

This route was run end to end with a phone, a small server running `hq edge` and a wildcard DNS
record, and a real claude.ai account. The phone has no shell, so everything below is done in the
app (Pairing, then Public address) except the edge machine's two commands.

1. **The edge machine.** Install `hq` from a signed release, set `edge.enabled`, `edge.domain`
   (for example `edge.example.com`), `edge.relay` and `edge.invite_bind` as in `docs/EDGE.md`, add
   one wildcard `A` record (`*.edge.example.com`) to the machine, and open TCP 443 and the relay's
   UDP ports. Open `invite_bind`'s UDP port only while you invite a device.
2. **Register the phone.** On the edge run `hq edge invite`. In the app, choose Register with an
   edge, paste the link, and type the six digits the phone shows into the edge's prompt. The
   phone now has a public name (`<id>.edge.example.com`) and uses the edge's relay.
3. **Turn the connector on.** In the same section choose Let Claude connect here and read the
   note about the certificate authority's agreement. HQ writes the connector settings for the
   phone's name, restarts, and gets its own certificate through the edge (a minute or two).
   `https://<id>.edge.example.com/.well-known/oauth-protected-resource` then answers from outside.
4. **Connect Claude.** In the app choose Allow a new connection, then in Claude add a custom
   connector with the address shown and press Connect.
5. **Approve.** The consent page is on the phone's own loopback address
   (`authorize_url: http://127.0.0.1:<port>`), so it is never public. A browser on the same
   device opens it directly. From another computer the redirect lands on that computer's own
   loopback address, so the request has to be finished on the phone (see Troubleshooting).

What it costs: the edge machine (the smallest cloud instance is enough) and nothing per message.
The phone must be on and reachable; whether it stays reachable while idle is device specific, so
test it before relying on it.

## Connect

1. In HQ, open Activity, then **Who can get in**, and choose **Allow a new connection** (or run
   `hq connector arm`). The window stays open for ten minutes and admits one connection.
2. In Claude, open Settings, then Connectors, add a custom connector with the URL HQ shows,
   and press Connect. Claude detects the sign-in method on its own; leave its defaults.
3. Your browser opens HQ's consent page. Check that the request arrived when you pressed Connect,
   pick what Claude may do, name the connection, and press Allow (Decline refuses it).

For Claude Code, add the same URL as an HTTP server (`claude mcp add --transport http hq
https://hq.example.com/mcp`) and authenticate when it asks; its sign-in uses a local callback.

## What Claude can do

The access level you approve maps onto the gateway's existing scopes:

| Choice | Reaches |
|---|---|
| Read only | Search and read notes, tasks and session logs. No changes. |
| Tasks | Read and update tasks only. |
| Notes and tasks | Everything Read only can, plus adding and editing notes and working tasks. No deleting or moving notes, no settings, no commands, no helpers. |
| Full | Every HQ tool, with the checks below. |

On top of the scope:

- **Your approval for high-risk calls.** Mail and other Google Workspace calls, a connected
  tool that sends, shares or deletes (only where you let this app act: `docs/security/LOCKBOX.md`,
  "Levels"), messages into your chat or an agent's mailbox, config changes, pairing a machine,
  reading or typing into a terminal pane, locking down a host, self-update, skill, slash-command
  and agent-definition edits, deleting a task, file reads and writes outside the vault (file
  edits, folder listings, git diffs, status and logs, exports to a path, convert and OCR),
  commits, PRs and clones, and `hq_ask` in full mode each wait for you. HQ sends
  the exact call to your chat (and the web inbox) with Approve and Dismiss. One approval runs that
  call once, with exactly those arguments. A client that takes MCP tasks gets a task back at once
  and fetches the result itself after you approve, so you do not have to tell it. Any other client
  waits 40 seconds and is then told it has not run (see "What the app is told while it waits"). A
  request, and a dismissal, lasts a day.
- **Notes and tasks need no approval.** Claude can create, edit, move and trash notes, and
  create and update tasks (tags, assignees and all), without asking you. A deleted note goes to
  `_trash/` and stays there for 30 days. The exception is the vault's system folders: `skills/`,
  `_commands/` and `agents/` (they become instructions), and `_system/`, `_threads/`, `_data/`,
  `_trash/` and `_mailboxes/` (HQ's own identity, history and mail). HQ's note tools do not
  write, move or trash anything in most of them for anyone, however the path is spelled
  (`./skills/x`, `Skills/x`): a skill or slash command changes only through `skill_manage` or
  `slash_command_manage`, which wait for you. Any other write, move or delete that touches one
  of those folders waits for you like the calls above. The note readers do not open `_data/`
  at all (it holds keys and the database), on any grant. A task Claude files or updates
  keeps its tags and assignees and sends nobody a message, not even your chat.
  An agent sees the task when it looks at its queue, never as something pushed at it.
- **Coding sessions are not gated**, so Claude can drive agents for you, but only in the host's
  HQ folder, `handoff_cwd_allow` folders and folders you approved when it asked, only the sessions it started (yours stay yours: it cannot drive them, list them, read their status or have a session it starts observe them), and
  every one it starts sends you a notice with what it was told and which sessions it observes.
- **Running commands takes a work pass** (`work_pass`): one card for one computer, one folder
  and up to 8 hours, then Claude builds and tests there in the strict helper sandbox without
  asking per command. Only a full ("Everything") connection has it: `docs/security/WORK_PASS.md`.
- **Provenance.** Tasks Claude writes are attributed to `mcp:connector/<connection name>`.
- **Limits and records.** 120 calls a minute per connection. Every call is logged (tool, outcome
  and a hash of its arguments, never the arguments) for 30 days: Settings shows the newest, and
  `hq connector log` lists them.

Two things to keep in mind. A Claude conversation reads web pages, mail and files, and text in
them can steer what Claude asks HQ to do; the checks above limit that, they do not make it
impossible. And whatever HQ's tools return becomes part of your Claude conversation, which
Anthropic stores under its own terms. If your vault holds things that must not leave it, choose
Tasks or Read only, or do not connect. The three named profiles, what each tool list holds and
how to move an existing connection to a narrower one are in `docs/security/CONNECTOR_PROFILES.md`.

## 3D models in the chat

Ask for an object ("make a 3D pen holder in HQ and show me"). The app draws it as a canvas note
with a `<model>` (`canvas` draw), then calls `hq_show` with that note. `hq_show` is listed for any
connection that may use `canvas_look`, so Full and Working helper, not Notes and tasks.

- An app that shows MCP Apps views gets a model in the chat that turns and zooms. The page is served
  by HQ (`resources/read ui://hq/model-viewer.html`), loads nothing from the network, and the mesh
  reaches it in the result's `_meta`, not in the model's context.
- Any app gets a picture of the four views and the note's path, to open in HQ.
- `canvas` with `action="export"` and `format="stl"` (printing, millimetres) or `"glb"` (other 3D
  programs) writes the files under `Exports/`.

An app keeps the tool list it saw when it connected. Refresh or reconnect it after HQ updates.

## What the app is told while it waits

A call that waits answers that it has not run, with a request id and when the request lapses. A
connection has three tools for its own requests, and no other connection's:

| Tool | Does |
|---|---|
| `approval_status` | Says where each request stands: waiting, approved and not yet run, done, failed, declined, lapsed, withdrawn or set aside. Looking never raises a new card. With `wait_seconds` (up to 120) it holds until you answer, so you need not tell the app that you did. |
| `approval_run` | Runs an approved call by its id, so nothing has to be typed again. It goes through the same checks as the call sent again: your yes is for that exact tool and those exact arguments, and is used once. |
| `approval_withdraw` | Takes back a request that still waits. It cannot answer one or undo your answer. Cards taken back in the last ten minutes still count toward the limit of five waiting, so asking and withdrawing in a loop cannot keep buzzing you. |

The app can say why it is asking (`why` beside the tool and arguments). The card shows it on its own
line as the app's words, which HQ has not checked. It is not part of what you approve.

When you say no, `POST /api/notifications/{id}/action` takes an optional `note` with `reject`, and
the app is given your words.

## Protocol versions and tasks

`/mcp` speaks the stateless 2026-07-28 protocol (`server/discover`, no `initialize`) and the older
ones (2025-11-25 back to 2024-11-05), each request saying which.

On 2026-07-28, a connection that declares `io.modelcontextprotocol/tasks` gets a task for a call
that waits on your approval. The call runs when the client next asks after it (`tasks/get`) once you
have allowed it: a client that has stopped asking runs nothing, and the same call sent again then
uses your approval as before. A computer that is off leaves the task waiting and your approval
unused. `tasks/cancel` takes a waiting card back; a call already running is not stopped. A finished
result is kept for at least an hour. A call that HQ was running when it restarted is reported as such
and is not run again. Only connector connections get tasks.

If a client breaks on 2026-07-28, set `mcp_connector.older_protocol_only: true` and restart HQ:
`/mcp` then answers as it did before, for every client.

## Manage connections

- Activity, **Who can get in** (web, Mac app and phone): every connected app and what it may do,
  **Change access**, **Disconnect**, and **Allow a new connection**.
- `hq connector status | arm [--minutes N] | disarm | grants [--all] | revoke <id> | off | log`,
  and `hq connector client add | list | remove` for apps other than Claude (next section).
- `off` and **Disconnect all** revoke every connection, cancel approvals in flight and close the
  window. `mcp_connector.enabled: false` removes the endpoints entirely.

Access tokens last an hour and the client refreshes them on its own. A connection has no time
limit: it ends only when you disconnect it, revoke it in HQ (`hq connector revoke`), or the client
disconnects, however long it sits unused. A refresh whose answer was lost on a weak link is honoured
once more for 10 minutes. A refresh token used again after that ends its connection and tells
you, since that means a copy exists somewhere else.

Refresh tokens are signed with a key kept on the connection's own record, which every backup carries.
That is what lets a phone that takes over HQ from a recent copy accept a refresh token its predecessor
issued after the copy, so a move does not make Claude ask to connect again.

A copy cannot know what you disconnected after it was made. So after HQ is restored from a backup, or
taken over without the old hub letting go first, every connection is **on hold**: its calls are refused
until you press **Turn back on** (Activity, **Who can get in**, or `hq connector resume <id>`). The app
keeps its token meanwhile, so turning it on is enough. A connection made after the copy is not in it, so
connect that app again. A planned move between two phones holds nothing.

### Changing what a connection may do

In Activity, **Who can get in**, choose **Change access** on the app, pick a level and **Save**. The
app keeps its tokens and does not connect again: its next call is judged by the new level. An app
that keeps a list of tools from before may need a new chat to see the ones it gained.

- Only the signed-in owner can do this (`POST /api/oauth/grants/{id}/scope`). An API key, the
  connection's own token and an HQ with no web sign-in are refused, and HQ's own screen control may
  not press it.
- The request names the level the screen showed. If it moved since, nothing changes.
- Lowering a level also lowers the Lockbox levels that connection had above it (all of them for
  Tasks only), and takes back approval cards for tools it can no longer call. Raising it later does
  not bring the Lockbox levels back.
- It does not stop helpers the app already started, or commands already running. Use **Stop
  everything** for that.

## Gemini, ChatGPT and other apps

Claude names itself with a published metadata document. Other apps do not, so you make each one a
client by hand and paste its details into the app. Nothing registers itself, and nothing here is
turned on until you run these steps.

1. In the app, open its custom connector or MCP server settings and read the callback address it
   shows for you. Copy it exactly.
2. `hq connector client add Gemini --redirect-uri <that address>`. HQ prints a client id
   (`hqclient_...`) and a secret (`hqs_...`) once, and the server URL. HQ keeps only a hash of the
   secret, so a lost secret means removing the client and adding a new one. Add `--no-secret` only
   for an app that cannot send one.
3. In the app, paste the server URL, then the client id and secret under its advanced or additional
   settings. HQ takes the secret in the form or in a Basic header, whichever the app sends.
4. `hq connector arm`, press Connect in the app, and approve it on HQ's consent page, where you
   choose what it may do. Pick Read only, Notes and tasks, or Working helper (vault notes and
   tasks, see `docs/security/CONNECTOR_PROFILES.md`) until you have watched it work.
5. `hq connector client list` shows what you added. `hq connector client remove <id>` removes it
   and disconnects everything it was granted. `hq connector revoke <grant id>` ends one connection.

**When HQ runs on a phone** there is no shell for `hq connector`, and Settings has no screen for
adding clients yet. Add the client with `POST /api/oauth/clients` (`{"name", "redirect_uris",
"with_secret"}`) from a signed-in web page; the reply is the only time the secret is shown. Then
choose Allow a new connection in the app instead of running `hq connector arm`. The approval page
answers only on the phone. To approve from a computer over USB, stop any HQ on that computer that
holds the same port, run `adb forward tcp:5678 tcp:5678`, and remove the forward afterwards.

If your public edge is `deploy/Caddyfile.connector`, it is a second gate: it admits only
Anthropic's address range, so a Gemini or ChatGPT call is turned away there before HQ sees it.
You decide whether to add that app's addresses or drop the two `@outside` lines (the OAuth checks are what protect HQ);
this is a change to your own server and HQ does not make it for you.

## Troubleshooting

- **Claude's redirect lands on `127.0.0.1` and shows another HQ or nothing** (phone route, Claude
  opened on another computer): that address is the computer's own, not the phone's. Finish the
  connection in a browser on the phone, or open the same `/oauth/authorize?...` address there
  while the window is open.

- **"HQ is not accepting new connections right now"**: the window is closed. Allow a new
  connection in Settings and press Connect again.
- **"This request has expired, was already answered, or was started in another browser"**:
  approve in the browser that Claude opened, within ten minutes.
- **Claude says it couldn't reach the server** with HQ ending TLS itself: the certificate may
  not be issued yet (the connector's TLS status says so, with the reason and the time of the
  next try), or the forwarder is not passing `acme-tls/1` connections through, which the CA needs
  to issue it.
- **Claude says it couldn't reach the server**: check that `https://<public_url>/mcp` answers
  `401` with a `WWW-Authenticate` header, and that `/.well-known/oauth-protected-resource` and
  `/.well-known/oauth-authorization-server` return JSON from outside your network.
- **"too many connection requests are waiting"** with a single public origin: someone is filling
  the window. Set `authorize_url` to a private origin.
