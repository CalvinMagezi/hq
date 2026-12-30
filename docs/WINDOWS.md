---
audience: start
order: 50
summary: "Install HQ on Windows: the full edition with WSL2, or HQ Lite."
updated: 2026-12-30
---

# HQ on Windows

There are two ways to run HQ on Windows. Pick by what your computer allows.

| | Full HQ (WSL2) | HQ Lite (native) |
|---|---|---|
| For | Your own PC, or any PC that can run WSL2 | Work computers that block WSL2, virtualization or installers |
| You get | Everything: coding agents, chat bots, every tool | Web app, tasks, notes, search, VS Code agents over MCP |
| Needs | WSL2 (an administrator turns it on once) | Nothing: one program in your user profile, no administrator |
| Not available | | Coding agents, the sandbox, chat bots, anything that sends your notes to another service |
| Guide | this page | [HQ_LITE.md](HQ_LITE.md) and [CORPORATE_WORKSTATION.md](CORPORATE_WORKSTATION.md) |

**Full HQ is the default and the better choice wherever it works.** Lite exists for the computers
where it cannot.

## Add this PC to the HQ on your phone

This is the common case: the phone holds HQ, and the PC runs coding agents and shows its screen.
Have the phone at hand, then in PowerShell (an ordinary window is fine):

```
& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Pair
```

Add `-Screen` to let HQ see and control this PC's screen too. The script installs WSL2 and Ubuntu if
they are missing, prepares them, installs `hq` there and shows a code. On the phone, in Helpers, tap
**Scan the code**, then type the six digits on the PC. The code works for ten minutes and the digits
for two. When the PC cannot show a code the phone can read, the link under it is on the Windows
clipboard and a picture of the code opens in the browser.

What to expect the first time:

- Windows asks for an administrator's approval to turn on WSL2, and may need a restart. Sign in
  again and the setup carries on by itself in a new window.
- Ubuntu asks you to make a username and password, sometimes in a window of its own. Finish that
  window first: until then every other command into Ubuntu waits.
- HQ cannot see or unlock a locked PC or the sign-in screen. After a restart or a power cut someone
  signs in once, and HQ comes back by itself.

Run the same line again at any time: each step looks at what is already done.

**Without the phone beside the PC.** On the phone, open Paired devices, tap **Add a computer**,
then **It runs Windows**, and send that line. It carries `-Join` and the link in place of `-Pair`,
so no code is scanned: the PC shows six digits and they are typed on the phone. The link works once
and for 30 minutes. If a restart comes in between, the setup asks for a new line.

## The installer picks with you

Without `-Pair`, for HQ that runs on this PC:

```
irm https://agent-hq.online/install.ps1 | iex
```

It first looks, without changing anything, at whether WSL2 works here, whether you can approve as an
administrator and whether virtualization is on. It recommends an edition and says why, and you can
choose the other. `-Edition full` or `-Edition lite` skips the question, `-DryRun` shows what it
would do, and `-Yes` accepts the defaults:

```
& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Edition lite -DryRun
```

For Full HQ it does sections 1 and 2 below for you. For HQ Lite it downloads the zip, checks the
release signature and its SHA-256, unpacks it under `%LOCALAPPDATA%\hq-lite` and starts it once to
see whether your computer lets it run. If a policy (AppLocker, Windows Defender Application Control,
Smart App Control) refuses, it removes the file and lists what you can do instead. It does not try
to get past the policy. It never elevates itself or changes security software, and names every
setting before it changes it. Lite builds are not code-signed yet, so the checksum shows the download
is intact, not who made it.

The rest of this page is what the installer does, by hand.

# Full HQ in WSL2

HQ, its coding-agent host and the agents it runs (Claude Code, Codex and the rest) all run inside
WSL2, which is a normal Ubuntu on your Windows machine. You use HQ from your Windows browser as
usual. Everything below happens once.

Two ways to use a Windows machine:

- **HQ runs on this PC.** Install HQ inside WSL2, open the web app in your Windows browser.
  Coding agents run in the same WSL2 install.
- **This PC runs coding agents for the HQ on your phone.** Install HQ inside WSL2 and pair it with
  the phone by QR code. No VPN needed.

You can do both on one PC.

## 1. Set up WSL2 (once)

In PowerShell as a normal user:

```
wsl --install -d Ubuntu
```

Restart if Windows asks, then open **Ubuntu** from the Start menu and create your Linux user. Then
make systemd the init system, which lets HQ's host run as a service. In the Ubuntu shell:

```
printf '[boot]\nsystemd=true\n' | sudo tee /etc/wsl.conf
sudo apt update && sudo apt install -y curl bubblewrap
sudo loginctl enable-linger "$USER"
```

- `bubblewrap` is the sandbox agents run in. Some Ubuntu kernels block the namespaces it needs. Only
  if the file `/proc/sys/kernel/apparmor_restrict_unprivileged_userns` exists, run
  `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` and keep it after reboots with
  `echo 'kernel.apparmor_restrict_unprivileged_userns = 0' | sudo tee /etc/sysctl.d/60-hq.conf`.
  The usual WSL kernel has no such file.

Then keep Linux running. WSL stops a distribution soon after its last window closes, even with
lingering on and HQ's services enabled, and nothing starts it when you sign in. Two settings fix
that. In `%USERPROFILE%\.wslconfig` (make the file if it is not there):

```
[general]
instanceIdleTimeout=-1
```

On a PC with 8 GB of memory or less, also give Windows room, with about half the memory:

```
[wsl2]
memory=3GB
swap=2GB
```

And in PowerShell, start Linux with no window at each sign-in:

```powershell
Set-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'HQ keeps Linux running' -Value 'conhost.exe --headless wsl.exe -d Ubuntu --exec sleep infinity'
```

Run `wsl --shutdown`, then sign out and in again.

A sleeping PC is not reachable. If it should stay reachable while plugged in:

```powershell
powercfg /change standby-timeout-ac 0
powercfg /change hibernate-timeout-ac 0
```

Keep your projects in the Linux file system (`~/projects`), not under `/mnt/c`: it is much faster
and agents handle permissions correctly there. Open them from Windows with
`\\wsl$\Ubuntu\home\<you>\projects` if you want to browse them in Explorer.

## 2. Install HQ (once)

In Ubuntu:

```
curl -fsSL https://agent-hq.online/install.sh | bash
export PATH="$HOME/.local/bin:$PATH"
hq install
```

Then follow the normal [quick start](../README.md#quick-start): add a model key with `hq env`, start
with `hq start all`, and open **http://localhost:5678** in your Windows browser (WSL2 forwards
localhost for you). To keep HQ running in the background, run `hq start all` from a systemd user
service as described in [deploy/README.md](../deploy/README.md).

## 3. Coding agents on this PC

Install the agent inside Ubuntu and sign in there, for example Claude Code (see its own install
instructions), then run:

```
hq host install
```

That starts the built-in host as a service. HQ on this PC uses it with no further setup: start a
session from the web app or `hq sessions spawn claude-code --cwd ~/projects/my-app`.

Agents started from the Workbench page run in `~/Documents/HQ` inside Ubuntu, which `hq host
install` and `hq host join` create. Open it from Windows Explorer at
`\\wsl$\Ubuntu\home\<you>\Documents\HQ` (the Workbench page shows the exact path). It stays in the
Linux file system on purpose: agents work much faster there and permissions behave correctly.

## 4. Pair this PC with your phone

`-Pair` above does this. By hand, inside Ubuntu:

```
curl -fsSL https://agent-hq.online/install.sh | bash -s -- --channel main --pair
```

or, with `hq` already there, `hq bridge pair --setup`. Both turn on the host's gate on loopback,
install the host and the bridge as services and show the code for the phone to scan. Details are in
[JOIN_A_MACHINE.md](JOIN_A_MACHINE.md). Revoke the PC on the phone, or with
`hq bridge revoke <id>` in Ubuntu.

WSL2's network sits behind Windows. The bridge dials out from this PC, so nothing needs opening.

### Older setup: Tailscale

Only needed for an HQ that is not on your phone.


Also install `openssh-server` and run `sudo systemctl enable --now ssh` in Ubuntu.
Both machines need [Tailscale](https://tailscale.com). WSL2 has its own network, so install it
**inside Ubuntu** (`curl -fsSL https://tailscale.com/install.sh | sh`, then
`sudo tailscale up --hostname <name>-wsl`); that Ubuntu is its own node on your tailnet and its
address is the one the other HQ connects to. Then pair as for any machine:

1. In Ubuntu: `hq host join` and copy the join code it prints.
2. On the HQ: `hq host add <code>` (or have its agent call the `host_add` tool). It prints one command
   starting with `hq host authorize`.
3. In Ubuntu: run that command.
4. On the HQ: `hq host check <name>`.

## 5. Let HQ see and control the Windows screen

Optional. In PowerShell, on this PC:

```powershell
& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Screen
```

It ends by asking HQ in Ubuntu to look at the screen once, so "Done" means it works. The screen
program is not code-signed yet: another antivirus than Windows' own can freeze it without saying so.
The installer names the antivirus it finds; add
`%LOCALAPPDATA%\hq-screen\hq-screen.exe` to its exceptions.

HQ still asks you before it looks or clicks. What it can and cannot do there is in
[SCREEN_CONTROL.md](SCREEN_CONTROL.md).

## Limits and troubleshooting

- If HQ says this PC is unreachable a minute or so after it was fine, Linux was stopped: check the
  sign-in entry and `.wslconfig` in section 1. Right after Linux starts, the host takes about twenty
  seconds to answer.
- Pairing that ends in "reaching the host: timed out" usually named a private relay
  (`--relay https://relay.…`). A private relay admits only devices registered with it; pair without
  `--relay`.
- `cannot sandbox the agent` when starting a session: `bubblewrap` is missing, or the sysctl in step 1
  is not set. `bwrap --ro-bind / / true` should print nothing.
- A coding agent sandboxed on Linux reads and writes freely by default (the `open` profile) but
  cannot reach HQ's own files or your credential directories. Paths that do not exist yet (a
  `~/.zshrc` you do not have) cannot be protected; see [AGENT_HOST.md](AGENT_HOST.md).
- Windows itself is reachable only as far as WSL2 shares it: files on `C:\` are under `/mnt/c`.
  Under `agent_host.sandbox.profile: strict` that is a read-only system area unless you add it
  to `agent_host.sandbox.writable`.
