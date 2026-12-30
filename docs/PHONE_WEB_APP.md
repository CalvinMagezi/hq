---
audience: owner
order: 35
summary: "Use HQ's web app on your phone from any network, while HQ stays on your own computer."
updated: 2026-12-30
---

# HQ on your phone, from anywhere

HQ runs on your computer. This puts its web app on your phone's Home Screen, and it keeps working on
mobile data or somebody else's Wi-Fi. There is nothing to install on the phone.

## Read this first

This gives your HQ a public web address, and **your sign-in is the only lock on it**. Anyone who
learns the address can load the sign-in page. To get further they need a one-time code from your
computer, or a phone you already signed in.

If you would rather have no public address at all, use Tailscale instead: install it on the computer
and the phone, then run `tailscale serve --bg 5678` on the computer (5678 is HQ's web port). Only
your own devices can then reach HQ.
What this door lets in, and what it does not protect against, is in
[security/PHONE_WEB_APP.md](security/PHONE_WEB_APP.md).

## What you need

- HQ on your computer, with `hq phone` in it (`hq phone --help` answers).
- A forwarder: an `hq edge` on a public machine, run by you or by somebody you trust
  ([EDGE.md](EDGE.md)). It passes the encrypted traffic on and cannot read it.
- A computer that stays switched on, awake and online. A sleeping computer does not answer.

## Set it up

1. **Ask whoever runs the forwarder for a link.** On the forwarder they run `hq edge invite`. The
   link works for 10 minutes.
2. **On your computer**, run:

   ```sh
   hq phone on --link '<the link>'
   ```

   It shows six digits. Read them to the person who runs the forwarder, who types them there. It
   asks you to agree to Let's Encrypt's terms (your address gets a certificate from them), turns on
   sign-in if it was off, keeps the bridge running, and waits until the address answers. Then it
   shows a QR code and a sign-in code.
3. **On the phone**, in this order:
   1. Scan the QR code with the camera. It opens in Safari.
   2. Tap Share, then **Add to Home Screen**.
   3. Open HQ from the Home Screen.
   4. Type the sign-in code there. The Home Screen app keeps its own sign-in, so a code used in
      Safari does not carry over.

The code works once, for 10 minutes. `hq phone code` makes another.

## When it does not work

```sh
hq phone status
```

It checks every link from the phone to your computer and says what to do about the first one that is
broken. Run it again after each fix.

| What you see | What to do |
|---|---|
| It worked yesterday, not today | Is the computer on, awake and online? Then `hq phone status` |
| The sign-in code is refused | Make a new one with `hq phone code`. After several wrong codes, wait 10 minutes |
| HQ's desktop app has Devices switched on | Switch it off: two bridges cannot share one computer |

## Switching it off, or losing the phone

- `hq phone off` closes the public address.
- A lost phone: on the computer open **Settings, Devices** and sign it out. It can no longer reach
  anything. HQ also signs out a device that goes unused for 90 days, unless you chose to keep it.

## For an agent helping someone set this up

Work from `hq phone status --json`. It returns `ready`, `url` and `steps`; each step has `name`,
`ok`, `detail` and, when it fails, `next`. Do what the first failing step's `next` says, then run it
again.

| Step | Who has to act |
|---|---|
| `sign_in`, `switched_on` | You: `hq phone on` |
| `forwarder` | The forwarder's owner sends a link, then types six digits |
| `hq_running`, `phone_door` | You: start or restart HQ |
| `from_outside` | You, with the owner: computer awake and online, bridge running |

Rules for doing this on somebody's behalf:

- Ask the owner before the first `hq phone on`: it puts their HQ at a public address. Say so in
  those words, and offer Tailscale.
- `hq phone on --agree-ca-terms` accepts Let's Encrypt's terms for them. Pass it only after they
  said yes.
- Give the sign-in code to the owner only, to type on their own phone. Never put it in a message,
  a note or a task.
- The six digits prove that the person typing them is looking at this computer. Do not relay them to
  anyone but the forwarder's owner, over a channel the owner already trusts.
