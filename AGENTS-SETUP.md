# Set up HQ for me (a guide for AI agents)

If you are a person: give this file, or its address, to your AI coding agent (Claude Code, Codex, Cursor or similar) and say "follow AGENTS-SETUP.md to set up HQ for me, on these devices: ...". Name the devices you have. The agent does the work and asks you only for the few things only you can do, such as tapping install on your phone or typing a key.

If you are the agent: this file is the entry point. Read the table, do only the sections that match the person's devices, run each command yourself, check the result, and stop to ask only where a step says ASK. Source and docs: https://github.com/CalvinMagezi/hq

HQ is a local-first AI agent hub: one program (`hq`) with a chat agent, a folder of markdown notes (the "vault"), a web app, and a supervisor for coding agents such as Claude Code and Codex. The intended home is an Android phone. Computers and servers join it, or HQ runs on one of them alone.

## Pick the path

Ask the person which devices they have and which one should hold HQ. If they do not know, recommend the first row they can do.

| The person has | Do |
|---|---|
| An Android phone (8 or newer, 64-bit) | Path A, then B for each computer |
| A Mac or Linux computer that should run coding agents for HQ on their phone | Path B |
| A Mac or Linux computer, no phone, HQ on the computer itself | Path C |
| A Windows PC | Path D |
| A Linux server or VPS | Path E |
| An iPhone | There is no iPhone app. HQ runs on one of the paths above, and the iPhone opens its web app in a browser. We have not tested every iPhone browser. |

## Rules for the agent

1. Never paste, print or log an API key or web token in the chat. When a secret is needed, the person types it into their own terminal or phone.
2. Do not use `sudo` unless a step says so. Do not edit files outside `~/.hq`, `~/.local` and the person's chosen vault folder. Never touch an existing vault or `~/.hq/config.yaml` of a working install.
3. Say what each step does in one plain sentence before you run it, and report the result in one sentence after.
4. If a command fails, read the error, try the fix under Troubleshooting, and retry once. If it still fails, stop and show the person the exact error.

## Path A: Android phone (the home base)

You cannot install an app on a phone from here, so give the person these steps and wait. The same steps with screenshots are at https://agent-hq.online/guides/install-android/ and the person can open https://agent-hq.online/get on the phone.

1. On the phone, download https://github.com/CalvinMagezi/hq/releases/latest/download/agent-hq-android.apk (under 100 MB; use Wi-Fi). The browser may warn the file can harm the device: tap Keep. HQ is not on the Play Store yet.
2. Android asks once to let that browser install apps: turn on Allow from this source, go back, tap Install. If Play Protect says App scan recommended, tap Scan app, then Install.
3. Open HQ. Three short screens: Welcome, the AI service, Start. Moving from another phone: choose Restore from a backup or a copy.
4. The person pastes an AI key (OpenRouter, Anthropic or another service) and taps Check key. They create the key on the provider's site, with a spending cap if the provider offers one. The key stays sealed on the phone.
5. Later changes: Settings, "Choose which AI HQ uses" picks the model for every chat and task.

Then tell the person:

- Updates come from inside the app: Settings, Updates. A new build is not a re-download.
- The phone must be allowed to run in the background or HQ stops answering. The app's Keep running screen lists the switches to change (`docs/KEEP_RUNNING.md`). A sleeping, unplugged phone is not yet shown to answer in time, so a charger helps.
- Their notes live only on the phone until they save a copy: Settings, "Backup and moving phones", "Save a copy now" (`docs/BACKUP.md`).
- If the app says "HQ has stopped" and Start HQ does not help, give them `docs/HQ_WONT_START.md`. Their first move is Save a copy of my Vault, never uninstall.
- Phone details: `docs/HQ_MOBILE.md`.

## Path B: a Mac or Linux computer that runs coding agents for the phone

The computer pairs with the phone by QR code and six digits. No account, no Tailscale and no VPN. The coding agent (Claude Code, Codex or similar) must already be installed and signed in on this computer.

1. Run `uname -sm`. Supported: `Linux x86_64`, `Linux aarch64`, `Darwin arm64` (Apple silicon) and `Darwin x86_64` (Intel Mac). On Windows, do this inside WSL2 (Path D).
2. Mac only: the installer must check a signature and a Mac has no tool for that yet. Run `command -v minisign || brew install minisign`. If `brew` is not found, the person installs Homebrew from https://brew.sh first (ASK). On Linux, the installer uses `minisign` or OpenSSL 1.1.1 or newer, which Ubuntu and Debian already have.
3. Run this in a terminal the person can see, because it shows a QR code:

   ```bash
   curl -fsSL https://agent-hq.online/install.sh | bash -s -- --pair
   ```

   It installs `hq` from a signed release, without the web app, and starts the pairing. If your terminal cannot draw the QR code, ask the person to run the same line in their own terminal window.
4. On the phone, in Helpers, the person taps Scan the code. The phone shows six digits. The person types them on the computer within two minutes (the code itself works for ten minutes, once).
5. The pairing turns on the computer's host gate on loopback and keeps the computer reachable as a login service. Check: the phone lists the computer under Helpers. On the computer, `hq bridge peers` lists the phone.

Details and the causes of each failure: `docs/PAIRING.md` and `docs/JOIN_A_MACHINE.md`. The Tailscale and join-code route in the second half of the join doc is the older path, for an HQ that is not on a phone.

## Path C: HQ on a Mac or Linux computer, no phone

1. Run `uname -sm`. Supported: `Linux x86_64`, `Linux aarch64`, `Darwin arm64` and `Darwin x86_64`. Any other system builds from source (Troubleshooting).
2. Mac only: `command -v minisign || brew install minisign` (see Path B, step 2).
3. Install:

   ```bash
   curl -fsSL https://agent-hq.online/install.sh | bash
   export PATH="$HOME/.local/bin:$PATH"
   hq --version
   ```

   The script installs `hq` to `~/.local/bin` and the web app files to `~/.local/share/agent-hq/web`, after checking the release signature and checksum. It follows the `stable` channel, which trails the newest build by a day or two. Tell the person to add the `export PATH` line to `~/.zshrc` (Mac) or `~/.bashrc` (Linux), and offer to do it.
4. Create the notes folder and config: `hq install`. It prints the vault folder.
5. Add an AI key (ASK). Which service do they have: OpenRouter, Anthropic or Google AI? With none, suggest OpenRouter (https://openrouter.ai/keys) and a key with a small spending limit. Do not take the key from them. They run `hq env` in their own terminal, or `hq env set openrouter` (it reads one line from standard input, hidden when typed, then tests the key). Providers: `openrouter`, `anthropic`, `google`, `cerebras`, `groq`, `deepseek`, `openai`.

   HQ starts on a low-cost model. Every message carries a lot of background text, so a premium model can cost around ten cents for one short reply. They switch on purpose, for one chat, with `hq chat -m <model>`.
6. Check: `hq doctor`. Expected before the first start: the database "not created yet", and a failing "no LLM backend" line until step 5 is done. On Linux it also reports "no sandbox backend" as a FAIL: with no sandbox, HQ's bash tool refuses every command, so chat works but the agent cannot run shell commands. Install `bubblewrap` (`sudo apt install bubblewrap`, ASK first) to fix it. Web search and OCR warnings are optional.
7. Start: `hq start all`. It runs in the foreground and serves the web app at http://localhost:5678, which needs no sign-in link on the same machine. Check from another terminal: `curl -s localhost:5678/health`, which answers with `"status":"ok"`.
8. First message: the person types a hello in the web app, or runs `hq chat`. If it answers, setup is done.
9. Keep it running after the terminal closes (ASK). Mac: `hq service install` (a LaunchAgent that starts HQ at login; `hq service status` checks it). Linux: `deploy/README.md` sets up systemd with signed automatic updates.

Tell the person: where their notes live (the vault folder `hq install` printed), that `hq start all` starts it again, that `hq update --check` shows whether a newer release exists and re-running the install line updates it, and that HQ is early software (0.9.x). Problems go to https://github.com/CalvinMagezi/hq/issues with the output of `hq doctor`, keys removed.

## Path D: a Windows PC

There is no native full build. In PowerShell:

```powershell
irm https://agent-hq.online/install.ps1 | iex
```

It looks at the computer and suggests one of two editions, and the person confirms: Full HQ inside WSL2 (Ubuntu), with coding agents, which may need administrator approval and one or two restarts (ASK before any restart; after one, run the same line again); or HQ Lite, a native edition with no administrator rights for work computers, with the web app, tasks, notes and MCP but no coding agents. Then open http://localhost:5678 in the Windows browser. Inside WSL2, keep the vault in the Linux file system (`~/`), not under `/mnt/c`, and follow Path B or C there. Details: `docs/WINDOWS.md`, `docs/HQ_LITE.md`, `docs/CORPORATE_WORKSTATION.md`.

## Path E: a Linux server or VPS

HQ on a server is private by default: reach it over Tailscale, never by opening port 5678 to the internet. Pick one:

- Hetzner form, about ten minutes: the person fills in https://deploy.agent-hq.online (a Hetzner account and token, a free Tailscale account, an SSH key, an AI key), then runs `ssh root@<server-ip> hq-join` and opens the link it prints. The web app asks for the AI key itself. See `docs/HETZNER.md` and `docs/FIRST_RUN.md`.
- Any Ubuntu 22.04 or newer server (x86_64 or aarch64): `deploy/README.md`. It provisions the box, installs signed releases and sets up a systemd timer that updates and rolls back on a failed health check (`docs/UPDATE_SYSTEM.md`). Only x86_64 has run on a real host so far.
- Docker: `docker run -d --name hq --restart unless-stopped -p 127.0.0.1:5678:5678 -v hq-data:/data ghcr.io/calvinmagezi/hq`. The first start prints a web token in `docker logs hq`. See `docs/DOCKER.md`.

A server can also be the hub for a phone that scans a pairing code from its Settings, Devices page (`docs/PAIRING.md`).

## Optional: Discord, Telegram, Claude

Only if the person asks. Each needs a token they create themselves, so walk them through it without seeing it.

- Discord: `docs/DISCORD-ACCESS.md`. Telegram: `docs/TELEGRAM-ACCESS.md`. Messages from the owner's own Telegram or Discord chat land in the same main chat as the app.
- Their own Claude Code or Claude Desktop reaching HQ on a paired computer: `hq claude add`, or `hq mcp install --target claude-code` for HQ on this machine (`hq mcp status` shows what is installed).

## Troubleshooting

- `hq: command not found`: `export PATH="$HOME/.local/bin:$PATH"` and try again.
- The installer says it cannot verify the download: on a Mac run `brew install minisign`; on Linux install `openssl` (1.1.1 or newer) or `minisign`. Then run the install line again.
- Port 5678 already in use: `lsof -i :5678` shows the holder. Stop it with the person's approval, or set `ws_port` in `~/.hq/config.yaml`.
- HQ will not start and the error mentions `config.yaml`: do not delete anything. HQ keeps `config.yaml.bak-last-good` beside it and restores it on start in builds that include config recovery (`docs/HQ_WONT_START.md`).
- Build from source (an unsupported system): install Rust (https://rustup.rs), then `git clone https://github.com/CalvinMagezi/hq.git && cd hq && cargo build --release -p hq-cli && install -m 755 target/release/hq ~/.local/bin/hq`. The first build takes several minutes. The web app needs bun (https://bun.sh): `cd apps/hq-web && bun install && bun run build`. Or install only the released web files with the install script's `--web-only` flag.
- Newest build instead of stable: add `--channel main` to the install line (`bash -s -- --channel main`).
- Anything else: run `hq doctor` and read what it flags, or open an issue.
