# The phone door

Threat model for `edge_apps.hq` (`docs/PHONE_WEB_APP.md`, `crates/hq-web/src/phone_door.rs`).

## What it is

A listener on `127.0.0.1` (port 47478, `edge_apps.hq_port` to change it) that the bridge's app door
pipes to. TLS ends on the owner's computer with a certificate for `hq-<label>.<forwarder domain>`.
The forwarder sees the name and byte counts, nothing inside ([EDGE.md](EDGE.md)).

It is off by default. Unlike every other HQ listener, **anyone on the internet can reach it** once it
is on, and certificate names are public (Certificate Transparency), so assume the address is known.

## What it lets in

| Caller | Gets |
|---|---|
| No credential | The web app's files, `/api/hello` without a proof query, the one-time-code exchange, and the chat socket with a single-use ticket |
| A device sign-in token | What the web app gets, as that device |
| The configured web token, an API key, a connector grant | `401`, the same as a wrong token |
| Anyone, on `/mcp`, `/oauth`, `/.well-known`, `/hooks`, `/health`, `/api/setup`, `/backup`, `/github/connect`, `/google`, `/connect/return` | `404` |

The door marks every request as forwarded and drops forwarding headers and `x-api-key` sent by the
caller, so nothing behind it is mistaken for a caller on this computer. It stays shut under Lite, and
when no web token is configured.

The configured web token is refused on purpose: it is long lived, it sits in a config file, and it
cannot be signed out per device. A stolen config does not open the public door.

## What protects the sign-in

`docs/security/WEB_AUTH.md` describes the code and the device tokens. Behind the door every caller
looks like the same client, so the limit of five wrong codes is shared by everyone: **a stranger who
knows the address can block new sign-ins for 10 minutes at a time, and keep doing it**. Devices
already signed in are not affected. Guessing a code is bounded by the global limit (20 wrong codes
burn the pending code).

## What it does not protect against

- **A bug in HQ's web server or web app.** The sign-in is the only lock, and the code behind it can
  run tools on the computer. A flaw before the sign-in check is reachable by anyone.
- **A signed-in phone that is stolen unlocked.** It is the owner until signed out.
- **Another program on the computer taking the port** while HQ is down and the bridge is up. It
  would receive the phone's requests, its token included. `hq phone off` restarts the bridge so the
  name stops being served.
- **The forwarder's owner** can cut the address off, see when it is used and how much, and point the
  name elsewhere. Pointing it elsewhere and getting a certificate for it would show in Certificate
  Transparency; nothing watches that today.
- **Flooding.** The forwarder's per-computer limits (16 connections, 2 MiB a second by default) are
  all that stands between a flood and the computer, and a flood uses them up for the owner too.
