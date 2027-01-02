---
audience: start
order: 40
summary: "Pair a computer with your phone using a QR code and six typed digits."
updated: 2026-11-19
---

# Pairing machines with a QR code

Native Bridge pairing connects two machines of one person with no hub, no account and no VPN. One
machine shows a QR code, the other scans it, the person types six digits, and from then on each
reaches the other by key alone over [iroh](https://github.com/n0-computer/iroh) (QUIC, hole
punching, an optional relay as the fallback).

The protocol, its attack notes and its residual risks are in
[security/PAIRING.md](security/PAIRING.md). The plan it belongs to is
[plans/native-bridge-sprint.md](plans/native-bridge-sprint.md), workstream W3. The code is the
`hq-bridge` crate. This page is for people who build on it and for anyone trying `hq bridge`.

Nothing starts by itself. The `hq` binary does not call the crate at start-up, and the `hq bridge`
command group is in every Linux and macOS build (the default `bridge` feature); Windows builds
leave it out, so a Windows machine pairs from WSL2.

## Try it between two terminals

```bash
cargo build -p hq-cli
```

On the machine that shows the QR code:

```bash
hq bridge pair
```

It prints a QR code and the same link as text (`hqpair://ticket/...`), then waits. On the other
machine:

```bash
hq bridge join                  # asks for the link: paste it and press Enter
```

(`hq bridge join <link>` also works, but a link on the command line is visible to every user of
the machine while it runs, and it holds the one-time code.)

The second machine prints six digits. Type them at the prompt on the first. The first pairs the
device only if they match, and only if you answer within two minutes. Then:

```bash
hq bridge serve                  # on either machine: stay reachable (an echo service)
hq bridge peers                  # who is paired, and which links are quantum safe
hq bridge ping <peer id>         # connect by key alone and time a few round trips
hq bridge doctor                 # walk paired, setup, gate, host, service and hub in order; first failure and its fix
hq bridge revoke <peer id>       # take a peer off the list
hq bridge run                    # the phone app's helper: JSON lines on stdin and stdout, see docs/HQ_MOBILE.md
```

With no `--relay`, a device uses `auto`: the relay of the edge it registered with, else the relay
its paired devices were paired through (the one most of them list), else none. A computer that
paired through a relay therefore still finds a hub that came back on a new address. `--relay none`
uses direct paths only, which is what two machines on one network need. `--relay default` adds n0's public relays, which are for development and testing, not for
production. `--relay <url>` uses a relay you run. `--no-addrs` keeps this machine's IP addresses
out of the ticket (smaller QR code; the other side then needs a relay to find the direct path).
`--bind <ip:port>` chooses where it listens. The default is every address, on a port chosen the
first time and kept beside the key (`bridge.port`), because a peer stores the address it was paired
at: with no relay to find a new one, a new port at every start would lose it. A change of the
machine's IP address still does, so give a machine that serves a site a fixed address.

A ticket works for 10 minutes (`--ttl` 10 to 3600 seconds) and once. Run `hq bridge pair` again for another device.

The key lives in `~/.hq/bridge/bridge.key` (mode 0600; a key that others can read is refused) and
the paired list in the `bridge_peers` table of the vault database.

## The link

```
hqpair://ticket/<base64url of a small JSON object>
```

The scheme is the constant `hq_bridge::LINK_SCHEME`. Whether to move to an https link, which the
platform can verify and which tells someone without the app where to get it, is an open owner
decision, so nothing else spells the prefix out. The parser ignores the case of the scheme and also
reads the older `hqpair1.<same body>` form. A ticket from the spike (layout 1) is refused with a
message saying it is from an older version.

On Android the app registers the scheme in its manifest so the stock camera can hand the link to
it:

```xml
<intent-filter>
    <action android:name="android.intent.action.VIEW" />
    <category android:name="android.intent.category.DEFAULT" />
    <category android:name="android.intent.category.BROWSABLE" />
    <data android:scheme="hqpair" android:host="ticket" />
</intent-filter>
```

The app handles it (`PairLinkActivity`): the link opens a confirmation screen and nothing is dialed
until the owner presses Pair. A VIEW intent for it was tried on an emulator and a phone; the stock
Camera app itself has not been tried yet (the spike's camera opened nothing for plain text).

## Using the library

All of it is in `hq_bridge`. A caller owns the process, the database and the person's screen.

```rust
let bridge = Bridge::start(BridgeConfig { key, bind, relay, name, with_addrs, advertise },
                           db, Some(echo_handler())).await?;   // None: dial only, accept nothing
```

Showing a QR code:

```rust
let mut open = bridge.open_ticket(Tuning::default()).await?;   // one throwaway endpoint
show(open.ticket.link());                                      // QR code and copy-paste text
while let Some(request) = open.requests.recv().await {         // ends when the ticket is over
    // request.name is untrusted text; request.joiner is the key; request.sas is what to expect.
    let typed = ask_person_to_type_the_digits();               // never a yes/no button
    let _ = request.decide.send(typed == request.sas);         // Err: the answer was too late
}
```

Scanning:

```rust
let ticket = Ticket::parse(&scanned_text)?;
match bridge.join(&ticket, &Tuning::default(), |digits| show_to_person(digits)).await? {
    JoinResult::Paired(joined) => { /* the host is recorded as a peer */ }
    JoinResult::Refused(why) | JoinResult::Declined { .. } => { /* tell the person */ }
}
```

Afterwards: `bridge.connect(&peer_id)` dials a paired peer and returns a connection whose streams
the other side's `StreamHandler` receives (`PeerStream { peer, send, recv }`, already checked
against the list). `bridge.revoke(&id)` writes the revoke and closes the peer's open connections
at once. `bridge.card()` is this machine's id and how to dial it. `hq_db::bridge` has the list
(`list`, `get`, `is_paired`, `revoke`).

`Tuning` holds the ticket's lifetime, the global backstop (1000 wrong codes), the per-source
limits (`LimitConfig`: 5 strikes per address, 20 per relay, 2 exchanges per source, 8 in all, 4096
sources remembered) and the two timeouts (10 s per step, 120 s for the person). The defaults are in
`code.rs`, `limits.rs` and `host.rs`.

### Handing over model access (`hq provision`)

The same exchange runs under `hq/provision/<version>` for `hq provision give` and `hq provision receive`:
someone with a paid model key hands it to another person's HQ in person, after typing the six digits that
person's screen shows. Nothing is paired. How to use it: [First run](FIRST_RUN.md), "Set up by someone you
trust"; the rules: `docs/security/PAIRING.md`, section 18.

### Registering a device with an `hq edge`

The same exchange runs under the protocol name `hq/register/<version>` for the edge (workstream
W1). The edge is the machine that shows the QR code; the device scans it.

```rust
// On the edge: implement Registrar (accept: record the device, say what to return; details:
// optional, how to dial the device back), then
let open = OpenTicket::open(PairingSpec { purpose: Purpose::Register, card, registrar, bind,
                                          relay, with_addrs, advertise, tuning }).await?;
// On the device:
let result = hq_bridge::join::join(bridge.endpoint(), &ticket, &JoinOptions::new(name, relays, addrs),
                                   |digits| show_to_person(digits)).await?;
// JoinResult::Paired(joined): joined.card is the edge's identity, joined.info is what the
// registrar returned (for instance the name it gave the device).
```

A registration adds no row to `bridge_peers`: an edge is not a peer that may open streams to the
device. W1 stores the card and the info itself. A pairing ticket cannot finish a registration and a
registration ticket cannot finish a pairing; both are covered by tests.

The macOS app ([DESKTOP.md](DESKTOP.md)) is the first graphical host: it shows the QR code, takes
the six digits typed by the person and revokes through the one running `Bridge`, using only this
library.

### Registering this device with an `hq edge`

The device side of the registration above. `hq bridge register <link>` (or `Bridge::register`)
joins the edge's invitation, shows six digits for the person at the edge to type, and on success
records the edge: its id, its domain, the name this device is reached at and the relay it offered
(`hq bridge edge` shows it, `hq bridge forget-edge` clears it, `hq_db::bridge::edge_get` and
`edge_set` are the table). The name must be `<label>.<domain>` where the label is the first 8
bytes of this device's own id in hex and the domain a plain DNS name the edge serves devices under, so
an edge cannot hand over another device's name; otherwise nothing is recorded. The relay the edge
offers is kept only when it is a plain https URL on a name (not an address, `localhost` or a local
name, no port or credentials), because `--relay auto` makes it this device's home relay. A device
that is already registered is left alone unless `--replace` is given.

A serving bridge (`hq bridge serve`, `run`; `Bridge::start_with_edge_door`) accepts the edge
protocol `hq/edge/1` from the registered edge and from no one else, and pipes each stream it opens
to the connector door (`--edge-door`: a socket path or a loopback `ip:port`; default
`mcp_connector.tls.door_listen`, else a private socket under the vault's
`_data/connector_door/`; `off` turns the protocol away entirely). Paired peers speak `hq/bridge/1` and
cannot open the edge protocol; the edge cannot open the service protocol. Forgetting the edge cuts
its open connections (at once through `Bridge::forget_edge`; from another process at its next
stream). `--relay auto` uses the registered edge's relay, so the edge can find this device.

## What pairing sets up

Pairing a hub with a machine wires both with no configuration. The **hub** holds HQ: the phone app
(its helper `hq bridge run`), or a computer that runs `hq bridge` with `--as hub`. The **machine**
runs coding agents for it: any other computer, which is the default for `pair`, `join` and `serve`.
Right after the six digits match, the machine sends one setup message on its own protocol
(`hq/setup/1`) and the hub answers. Each side then has:

| Side | What it gets |
|---|---|
| Machine | its host gate offered to the hub as the service `gate`; the hub's gate key in `gate_authorized_keys`, from `127.0.0.1` only, labelled `bridge:<first 8 hex of the hub's id>`; a forward on a loopback port to the hub's `web`; a key minted for this machine alone for the hub's `/mcp`, which starts limited (see below) |
| Hub | its paired-devices door (`bridge.web_listen`) offered as `web`; a forward on a loopback port to the machine's `gate`; a host named after the machine (`tcp` transport at that forward, with a gate key made for it under `~/.hq/gate/`); the machine's own forward as the `/mcp` address for agents launched there |

Ports are picked on each side from 47400 to 47999 and kept. What was set up lives in the database
(`bridge_setup`), never in `config.yaml`; the hub keeps only a hash of the machine's key. A restart,
or running setup again, reuses the ports and the key; a new pairing starts setup over with a new
key and revokes the old one.

**What a computer may do with HQ.** Every computer starts **limited**: helpers run on it and
`hq send` works, but its key cannot open your HQ. To give one more, open HQ on the phone, go to
Settings, then Computers and tools, find the computer and tap **Give full access**. Full access
means whoever uses that computer can use all of your HQ: `hq task`, HQ in Claude, `hq backup pull`
and lending your hub a model all need it. **Limit access** takes it back at once. Nothing is changed
or restarted on the computer either way. A computer you name in `bridge.standbys` can pull backups
without it, since it already holds a copy.

Revoking the peer from either side cleans both sides of the pairing. The revoking side marks the peer
revoked, removes its setup row and device keys, prunes gate lines, closes forward listeners, and closes
open connections with code 403 and reason `revoked`. The other side learns of the revocation from this
connection close (or on its next dial if it was offline or disconnected) and runs the same local cleanup.
Only an explicit revoke says `revoked`: a peer this side has no row for hears `not paired`, and a
database error `unavailable`, and neither drops the other side's pairing. A hub deletes the gate key
it made for a revoked machine; a revoke learned from the peer also removes the Claude entries for it.

```bash
# On the laptop, with the phone app open on its pairing screen:
hq bridge join            # paste or scan the phone's link, then type the digits on the phone
hq bridge serve           # keeps the forward and the gate service up
```

`hq bridge pair` or `join` on a machine (setup is the default for one; `--no-setup` pairs only, `--as hub` never sets up) also takes the owner's steps below: it
turns the gate on at `127.0.0.1:7747` when `agent_host.gate_listen` is unset, installs the host and,
after the pairing, `hq bridge serve` as login services, and names the machine after itself. See "One
command, for the phone app" in [JOIN_A_MACHINE.md](JOIN_A_MACHINE.md).

Two things stay with the owner. The machine offers its gate only when `agent_host.gate_listen` is a
loopback address that `agent_host.gate_allowed_sources` admits (`hq bridge serve` prints a one-line
hint otherwise; setup never moves the gate). The hub offers `web` only when `bridge.web_listen` is
set and the web token is on. A computer pairing as a hub keeps `hq bridge serve --as hub` running
so the machine can reach it; a machine that could not reach the hub tries again at its next
`hq bridge serve`. Two hubs, or two machines, pair as peers and set nothing up.

Anything configured by hand wins: a service, forward, host or remote MCP entry with the same name
or port as one setup would make keeps the configured one, so a setup written by hand keeps working.

### Using HQ in Claude

The hub's `/mcp`, reached through the forward and opened with the machine's own key, is also what
Claude Code and Claude Desktop on that computer can use. They see your HQ only on a computer you
gave full access; on a limited one they can only send text. Nothing is written to them unless you
say so:

```bash
hq claude add             # Claude Code (user scope) and Claude Desktop; name the hub if there are two
hq claude status
hq claude remove          # only what `hq claude add` wrote
```

After `hq bridge pair` or `hq bridge join` has set the machine up, the command asks once on a
terminal (`[Y/n]`) and otherwise prints `hq claude add <hub>`. The desktop app has the same thing
under Claude, "Use HQ in Claude", with an Add or Remove button per hub.

- **Claude Code** gets a user-scope HTTP server at `http://127.0.0.1:<port>/mcp` with an
  `x-api-key: <key>` header, written by HQ straight into Claude Code's user config (`~/.claude.json`,
  or the one in `CLAUDE_CONFIG_DIR`) so the key is never on a command line. The file is left
  mode 0600. The name is `hq`,
  or `hq-<hub>` when `hq` is taken by something else. An entry counts as ours only when its URL
  is the forward's address. Without `claude` on `PATH` this part is skipped.
- **Claude Desktop** gets `mcpServers.hq` in `claude_desktop_config.json`, set to this computer's
  absolute `hq` path with `mcp-serve --remote <hub>`. That entry holds no key: `hq` reads it from
  its own database. The file gets a dated backup (`.bak-YYYY-MM-DD`, the first change of the day),
  is replaced whole, and is left alone if it is not valid JSON. Without Claude Desktop's folder this
  part is skipped.

Revoking the hub (`hq bridge revoke`, or Revoke in the desktop app) removes these entries first. A
revoke from the library alone, or from the phone's helper, does not know where Claude is and leaves
them; `hq claude remove` takes them out while the setup row exists.

The same hub rows also make the hub a remote MCP server for HQ itself (the tools `<hub>_discover`
and `<hub>_call`, only on a live user turn). One resolver builds that list for every caller, and a
`remote_mcp` entry in `config.yaml` with the same name wins.

## Services and forwards by hand

Once two machines are paired, each can offer the other named services and reach the other's through
local ports. Pairing does this for a hub and a machine (above); the same pieces can also be set by
hand, for other pairs or other services. Configure them in `~/.hq/config.yaml`; `hq bridge serve`
(and the phone app's `hq bridge run`) reads it at start.

```yaml
# On the phone: offer the web app to paired devices, and reach the laptop's host gate.
bridge:
  web_listen: 127.0.0.1:5690        # the paired-devices door of the web server (below)
  followers: [<machine id>]           # phones that may show this HQ: each is handed the web sign-in (service `hub-follow`)
  standbys: [<machine id>]            # devices that may keep a live copy of the vault (service `hub-replica`);
                                      # on a phone, "Let it keep a copy of HQ" in Pair a device writes it
  services:
    web: 127.0.0.1:5690
  forwards:
    - peer: <laptop id from `hq bridge peers`>
      service: gate
      listen: 127.0.0.1:47490       # the phone's host entry for the laptop points here

# On the laptop: offer the host gate, and reach the phone's web app.
bridge:
  standby_of: <phone id>              # keep a live copy of the phone's vault (the phone lists this laptop in `standbys`)
  services:
    gate: 127.0.0.1:7747            # agent_host.gate_listen
  forwards:
    - peer: <phone id>
      service: web
      listen: 127.0.0.1:47480       # open http://127.0.0.1:47480 here
```

A service name is lowercase letters, digits and `-`. A service leads to a loopback port with a fixed
number or an absolute socket path, chosen by the machine that offers it: the other side only names
it and never chooses an address. A service may not lead to the web server's own port; give paired
devices the web app through `bridge.web_listen`, a second listener the web server opens only when
the web token is set, which serves the web app, `/api`, `/ws` and `/mcp` with an API key or a launched agent's session token, and never
the claude.ai connector's OAuth paths. A forward listens on a loopback port or on a unix socket
(below). The services use their
own protocol name (`hq/svc/1`), offered only by a machine that has services, and admitted only from
paired peers; revoking a peer closes its open streams.

### A forward only HQ can use

Every process on a machine can open a loopback port, and on a phone that means every app. A forward
can listen on a unix socket instead: give `listen` an absolute path (or `unix:<path>`). The bridge
makes the socket's directory `0700` when it is missing, refuses a directory anyone else can write or
that is a link, makes the socket `0600`, and leaves a socket that another running bridge still
answers on alone. Only this user's processes can connect, which on Android means only the HQ app.
The path must fit the OS limit (103 bytes on macOS, 107 on Linux and Android). Windows has no such
forward.

An `openai-compatible` backend reaches a model through such a forward with `unix_socket`. Its
`endpoint` keeps only the path; the host part is not used for the connection but is sent as `Host`,
and `localhost` is what Ollama accepts. If the laptop's model ignores the `tools` field (HQ's chat
then never calls a tool), add `prompted_tools: true` to the phone's backend entry: HQ describes the
tools in the prompt and reads the model's `<tool_call>` tags back (`docs/architecture/model-selection.md`).

```yaml
# On the phone: use the laptop's model, and the cloud when the laptop is away.
bridge:
  forwards:
    - peer: <laptop id>
      service: llm
      listen: /data/data/<app id>/files/hqhome/.hq/bridge/llm.sock
      fail_fast_secs: 3                # move to the cloud quickly when the laptop is away
      when: direct                     # optional: never over mobile data through a relay

backends:
  primary: laptop
  fallbacks: [cloud]
  backends:
    - name: laptop
      kind: openai-compatible
      endpoint: http://localhost/v1
      unix_socket: /data/data/<app id>/files/hqhome/.hq/bridge/llm.sock
      model: qwen3:8b
    - name: cloud
      kind: openrouter
      model: <model>

# On the laptop: offer the local model to the phone only.
bridge:
  services:
    llm:
      to: 127.0.0.1:11434
      peers: [<phone id>]
```

A service written as `name: address` is open to every paired device. Written as `to:` and `peers:`,
it is open only to the machine ids listed (`hq bridge peers`); any other paired device is told the
service does not exist, as for a name that is not offered. Give a service that asks for no
credential of its own, such as a local model, a `peers` list, so a tablet or second laptop paired
later does not get it by default.

`bridge.share_model` is the shorter way to lend a model, and the one the desktop app's "Share this
computer's model" switch uses. It offers the model server as `llm` to this machine's hubs only: a
peer pairing set up as its hub (read at every stream, so a revoke counts at once) or the peer of a
configured forward to a hub's `web`. No id needs copying. It cannot be combined with a hand-made
`services.llm`.

```yaml
# On the laptop, instead of services.llm:
bridge:
  share_model:
    to: 127.0.0.1:11434      # the default: Ollama
    model: qwen3:8b          # optional: the model hubs are told to use
```

With `share_model` (or the desktop app's switch) nothing needs setting on the phone either. The
laptop tells each hub pairing set up with it which model it lends (`hq/share/1`), and the hub's
bridge opens a forward to it on a socket only HQ can open, with `fail_fast_secs: 3`, and lists it in
`~/.hq/bridge/shared-models.json`. HQ then puts that model in front of the configured `backends:`
chain: it becomes the primary under the laptop's setup name, and the configured primary its first
fallback, so a chat turn moves to the cloud within about 3 s of the laptop closing. Nothing is
written to `config.yaml`, and an install with no `backends:` chain is left on the router it uses.
When the laptop stops sharing, or is revoked, the forward and the listing go within a few seconds.
A model the laptop's server says takes no tool calls gets `prompted_tools`. The phone's own
`backends:` entries and forwards for the same laptop, set up by hand, keep working beside it.

Give the forward `fail_fast_secs` when the service has a fallback. Without it, a request through a
forward to a device that is away waits for the dial (up to 20 s) or for the service's answer (10 s
when the device stopped answering, such as a laptop whose lid closed), and every request waits
again. With `fail_fast_secs: 3`, the first request gives up after 3 s, the device is marked
unreachable, and later requests end at once, so the backend chain moves to the next backend
straight away. Each request while the device is unreachable asks for one background try (one at a
time, nothing on a timer); once a try reaches the service, requests go through again. Leave it
unset for forwards with no fallback, such as the web app or the host gate, where a slow answer is
better than none. It takes 1 to 20.

Give the forward `when: direct` to use the device only over a direct path, never through a relay:
on a metered phone, a long prompt then never crosses mobile data to reach the laptop. A freshly
dialed connection gets 2 s to move from the relay to a direct path (most do within a second on the
same network); while only a relay reaches the device, every request through the forward ends at
once, so the backend chain moves to the next backend. The connection is kept, and requests go
through again as soon as it finds a direct path. It gates new requests, not bytes: the dial's
handshake and keepalives go through the relay, a request already streaming when the path falls back
to the relay finishes there, and a device that vanished while on the relay is noticed only when the
connection times out. The default, `when: any`, takes whichever path there is.

Ollama's default context (4096 tokens on smaller machines) is shorter than HQ's prompt, and Ollama
cuts the prompt without an error; set `OLLAMA_CONTEXT_LENGTH` (or the Ollama app's context length) to
at least 32768. `hq doctor` dials the socket when the primary backend has one.

### Signing in at a forward

The web app keeps its sign-in per address, so open it at the forward's address and sign in there
once: on the phone, Settings, Devices, **Sign in another device**, then type the code into the
**Use code** box on the laptop. The desktop app's **Open HQ** window is one more address and signs in
the same way ([DESKTOP.md](DESKTOP.md#opening-your-phones-hq-for-the-first-time)).
List that origin in the phone's `web_allowed_origins` if the browser shows it as refused.

## What listens, and when

| Listener | When |
|---|---|
| Long-term endpoint (one UDP socket) | Between `Bridge::start` with a handler and `shutdown`. `hq bridge serve` runs it until interrupted |
| Throwaway endpoint (one UDP socket per ticket) | From `open_ticket` until the ticket is used, expired or burned. `hq bridge pair` runs it until then |
| The edge protocol on the long-term endpoint | Whenever a serving bridge has an edge door (the default); the gate admits only the registered edge. `--edge-door off` removes it |
| Connection to the connector door | One per stream the edge opens, made by the bridge, to the door's socket (or opted-in loopback port) only |
| The service protocol on the long-term endpoint | Whenever a serving bridge has `bridge.services`, or offers `gate` or `web` for setup; the gate admits only paired peers |
| The setup protocol on the long-term endpoint | On a hub, whenever its bridge runs (`hq bridge run`, or `--as hub`); the gate admits only paired peers. A machine never accepts it |
| One TCP port per forward on loopback, or one unix socket in a private directory | While `hq bridge serve` or `hq bridge run` runs with `bridge.forwards`, and one port per setup row |
| The web server's paired-devices door, on loopback | While the web server runs with `bridge.web_listen` and the web token set |

`hq bridge run` is both: the long-term endpoint for as long as it runs, and one throwaway endpoint while
a ticket is open. The Android app starts it only after the owner turned paired devices on.

Without a handler, `Bridge::start` binds a socket to dial out but accepts no protocol. The commands
`join`, `ping`, `peers` and `revoke` never accept a connection.

## Tests

```bash
cargo test -p hq-db bridge
cargo test -p hq-bridge                       # unit tests and the loopback end-to-end tests
cargo test -p hq-bridge --test setup          # setup after pairing, two machines on loopback
cargo clippy -p hq-cli --all-targets -- -D warnings
cargo test -p hq-cli --bin hq -- bridge_commands bridge_control
```

`bridge_control` drives two machines through the JSON-line control channel the phone app uses (pairing with
typed digits, wrong digits, ping, revoke, probe and redial). The Android side has JVM unit tests
(`cd apps/android && ./gradlew :app:testDebugUnitTest`).

The end-to-end tests use real iroh endpoints on loopback with no relay, the real migrated schema,
and `::1` as a second source address. They need no network. The spike's tests carry over: its
file-mode and symlink tests of the paired text file became the database tests (a failing database
closes the gate) and the key-file mode test, and its single global attempt budget became the
per-source and backstop tests.
