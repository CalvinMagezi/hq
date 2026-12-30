#!/usr/bin/env bash
# Installs the hq CLI from a signed release of github.com/CalvinMagezi/hq.
#
#   curl -fsSL https://agent-hq.online/install.sh | bash
#   curl -fsSL https://agent-hq.online/install.sh | bash -s -- --channel main --prefix ~/bin
#   curl -fsSL https://agent-hq.online/install.sh | bash -s -- --pair    # a computer for the phone's helpers
#   curl -fsSL https://agent-hq.online/install.sh | bash -s -- --join 'hqpair://...'    # the line the phone gives
#
# It downloads the channel pointer and manifest, verifies their minisign signatures
# against the key below, checks the archive SHA-256, and only then installs the binary.
# Everything runs inside main(), so a truncated download executes nothing.
set -euo pipefail

REPO="CalvinMagezi/hq"
BASE_URL="https://github.com"
# Must match release/minisign.pub in the repository.
PUBKEY_LINE="RWTSi05PPMb9UVVnGilhLWT7h/mjQ1VjfAEXszxJB/Er8UEsCXFc3o1/"
# The second signature, for a machine with neither minisign nor an OpenSSL that can check Ed25519 (a Mac
# with no Homebrew). The release also signs each file with ECDSA P-256, which the system openssl checks.
# Base64 of the DER public key in release/fallback-signing.pub. Empty until that key exists.
FALLBACK_PUBKEY=""

CHANNEL="stable"
PREFIX="${HQ_PREFIX:-$HOME/.local/bin}"
WEB=1
WEB_ONLY=0
PAIR=0
JOIN=""
AT_LEAST=""
WORK=""
USE_FALLBACK=0
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/agent-hq"

die() { echo "install: $*" >&2; exit 1; }
say() { echo "==> $*"; }
cleanup() { [ -z "$WORK" ] || rm -rf "$WORK"; }

usage() {
    cat <<'USAGE'
usage: install.sh [--channel stable|main] [--prefix DIR] [--no-web | --web-only] [--pair]
                  [--join LINK] [--at-least VERSION]

  --channel   release channel (default: stable)
  --prefix    directory for the hq binary (default: ~/.local/bin, or $HQ_PREFIX)
  --no-web    skip the web UI (installed under ~/.local/share/agent-hq/web)
  --web-only  install only the web UI, for an hq built from source (any platform, no bun)
  --pair      set this computer up to run helpers for the HQ on your phone: install hq without
              the web UI, then run `hq bridge pair --setup`, which shows a code for the phone to scan
  --join      the same, from the other side: LINK is the one the phone shows (Pair a device, Add a
              computer). This computer then shows six digits to type on the phone. Nothing is typed
              here, so a coding agent can run it for you
  --at-least  the version the phone runs: when the stable release is older, take the main channel

The first download is verified with the minisign tool when it is installed, otherwise with
OpenSSL 1.1.1 or newer, otherwise (on a Mac with neither) with the release's second, ECDSA
signature and the system openssl. Whichever runs, nothing is installed until it verifies.
USAGE
}

platform() {
    local os arch
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os/$arch" in
        Linux/x86_64) echo "linux-x86_64" ;;
        Linux/aarch64 | Linux/arm64) echo "linux-aarch64" ;;
        Darwin/arm64) echo "darwin-aarch64" ;;
        Darwin/x86_64)
            # Under Rosetta uname reports x86_64 on Apple Silicon.
            if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
                echo "darwin-aarch64"
            else
                echo "darwin-x86_64"
            fi
            ;;
        MINGW*/* | MSYS*/* | CYGWIN*/*)
            die "This script is for Linux and macOS. On Windows run, in PowerShell: irm https://agent-hq.online/install.ps1 | iex   (it offers Full HQ in WSL2 or HQ Lite). Guide: https://agent-hq.online/install/#windows"
            ;;
        *) die "no prebuilt binary for $os $arch. Build from source: https://github.com/$REPO#install-from-source" ;;
    esac
}

# What this computer can be, said before anything is downloaded. Informational: it never stops the
# install. Works with the bash 3.2 and BSD tools a Mac ships.
preflight() {
    local plat mem_kb free_kb mem_gb free_gb dir notes="" roles
    plat="$(platform)"
    case "$(uname -s)" in
        Darwin) mem_kb=$(( $(sysctl -n hw.memsize 2>/dev/null || echo 0) / 1024 )) ;;
        *) mem_kb="$(awk '/^MemTotal:/ { print $2 }' /proc/meminfo 2>/dev/null || echo 0)" ;;
    esac
    dir="$PREFIX"
    while [ ! -d "$dir" ] && [ "$dir" != "/" ]; do dir="$(dirname "$dir")"; done
    free_kb="$(df -Pk "$dir" 2>/dev/null | awk 'NR == 2 { print $4 }')"
    mem_gb=$(( ${mem_kb:-0} / 1024 / 1024 ))
    free_gb=$(( ${free_kb:-0} / 1024 / 1024 ))
    say "This computer: $plat, ${mem_gb} GB memory, ${free_gb} GB free"
    if [ ! -w "$dir" ]; then
        echo "    cannot write to $dir: pass --prefix DIR for a folder you own (default: \$HOME/.local/bin)"
        notes="x"
    fi
    for tool in claude codex; do
        command -v "$tool" >/dev/null 2>&1 && echo "    helper found: $tool"
    done
    command -v claude >/dev/null 2>&1 || command -v codex >/dev/null 2>&1 \
        || echo "    no coding agent yet (Claude Code or Codex): install one and sign in before starting a helper"
    command -v gh >/dev/null 2>&1 || echo "    no gh: helpers cannot open pull requests from here"
    roles="a helper host"
    if [ "$mem_gb" -lt 4 ] || [ "$free_gb" -lt 5 ]; then roles="a light helper host only (needs 4 GB memory and 5 GB free)"; fi
    if [ "$mem_gb" -lt 16 ] || [ "$free_gb" -lt 40 ] || ! command -v cargo >/dev/null 2>&1; then
        roles="$roles, not a build host (needs 16 GB memory, 40 GB free and Rust)"
    fi
    echo "    verdict: this computer can be $roles"
    [ -z "$notes" ] || echo "    fix the line above first, the install cannot finish without it"
}

# Other hq binaries on PATH: an old Bun-era script fails with "env: bun: No such file", and any
# hq earlier on PATH than the one just installed is the one that runs.
warn_other_installs() {
    local first other
    first="$(command -v hq 2>/dev/null || true)"
    if [ -n "$first" ] && [ "$first" != "$PREFIX/hq" ]; then
        echo
        echo "warning: $first comes before $PREFIX/hq on your PATH, so typing hq runs that one."
    fi
    # `type -a` lists every hq on PATH in order; only files other than the new one matter.
    for other in $(type -ap hq 2>/dev/null | sort -u); do
        [ "$other" = "$PREFIX/hq" ] && continue
        if head -c 64 "$other" 2>/dev/null | grep -q 'bun'; then
            echo "warning: $other is the old Bun-based hq; remove it with: rm '$other'"
        fi
    done
}

fetch() { curl --proto '=https' --tlsv1.2 -fsSL --max-time 600 -o "$2" "$1" || die "could not download $1"; }

# Whether the file exists. Only the server saying it does not counts as no: any other trouble
# stops the install rather than quietly reading a different file.
published() {
    local code
    code="$(curl --proto '=https' --tlsv1.2 -sSL --max-time 600 -o /dev/null -w '%{http_code}' "$1")" || die "could not reach $1"
    case "$code" in
        200) return 0 ;;
        404) return 1 ;;
        *) die "could not download $1 (HTTP $code)" ;;
    esac
}

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
    else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# A string field of the flat JSON the release tooling writes, e.g. "version": "0.9.1".
json_string() { sed -n "s/^[[:space:]]*\"$1\":[[:space:]]*\"\\([^\"]*\\)\".*/\\1/p" "$2" | head -n 1; }

# The sha256 of the manifest artifact called $1.
artifact_sha256() {
    awk -v n="$1" '
        /"name":/ { current = ($0 ~ "\"" n "\"") }
        current && /"sha256":/ { gsub(/.*"sha256":[[:space:]]*"/, ""); gsub(/".*/, ""); print; exit }
    ' "$2"
}

# Verifies a minisign signature (file signature and trusted comment) with OpenSSL 1.1.1+.
# Arguments: message-file signature-file.
verify_openssl() {
    local msg="$1" sigfile="$2" w ok=1 openssl_bin
    openssl_bin="$(find_openssl)" || return 2
    w="$(mktemp -d)"
    {
        printf '%s' "$PUBKEY_LINE" | base64 -d > "$w/pub.raw" 2>/dev/null &&
        [ "$(wc -c < "$w/pub.raw" | tr -d ' ')" -eq 42 ] &&
        [ "$(head -c 2 "$w/pub.raw")" = "Ed" ] &&
        tail -c 32 "$w/pub.raw" > "$w/key.raw" &&
        { printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'; cat "$w/key.raw"; } > "$w/pub.der" &&
        sed -n 2p "$sigfile" | base64 -d > "$w/sig.raw" 2>/dev/null &&
        [ "$(wc -c < "$w/sig.raw" | tr -d ' ')" -eq 74 ] &&
        [ "$(head -c 2 "$w/sig.raw")" = "ED" ] &&
        [ "$(dd if="$w/sig.raw" bs=1 skip=2 count=8 2>/dev/null | od -An -tx1 | tr -d ' \n')" = "$(dd if="$w/pub.raw" bs=1 skip=2 count=8 2>/dev/null | od -An -tx1 | tr -d ' \n')" ] &&
        tail -c 64 "$w/sig.raw" > "$w/sig.bin" &&
        "$openssl_bin" dgst -blake2b512 -binary "$msg" > "$w/hash.bin" &&
        "$openssl_bin" pkeyutl -verify -pubin -inkey "$w/pub.der" -keyform DER -rawin -in "$w/hash.bin" -sigfile "$w/sig.bin" >/dev/null 2>&1 &&
        { sed -n 3p "$sigfile" | sed 's/^trusted comment: //' | tr -d '\r\n' > "$w/comment.txt"; } &&
        sed -n 4p "$sigfile" | base64 -d > "$w/global.bin" 2>/dev/null &&
        [ "$(wc -c < "$w/global.bin" | tr -d ' ')" -eq 64 ] &&
        { cat "$w/sig.bin" "$w/comment.txt"; } > "$w/global.msg" &&
        "$openssl_bin" pkeyutl -verify -pubin -inkey "$w/pub.der" -keyform DER -rawin -in "$w/global.msg" -sigfile "$w/global.bin" >/dev/null 2>&1
    } && ok=0
    rm -rf "$w"
    return "$ok"
}

# An OpenSSL that can verify Ed25519 with -rawin and compute BLAKE2b (not macOS's LibreSSL).
find_openssl() {
    local candidate
    for candidate in openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
        if command -v "$candidate" >/dev/null 2>&1 && "$candidate" version 2>/dev/null | grep -q '^OpenSSL'; then
            command -v "$candidate"
            return 0
        fi
    done
    return 1
}

# A release made before the second signature existed has no .ecdsa file.
fetch_fallback_signature() {
    curl --proto '=https' --tlsv1.2 -fsSL --max-time 600 -o "$2" "$1" ||
        die "this release has no second signature, and nothing else here can verify it: install minisign (brew install minisign) and run this again"
}

# Verifies the release's ECDSA P-256 signature (<file>.ecdsa, DER) with any openssl, LibreSSL included.
verify_fallback() {
    local msg="$1" sigfile="$2" w ok=1
    w="$(mktemp -d)"
    {
        echo '-----BEGIN PUBLIC KEY-----'
        printf '%s\n' "$FALLBACK_PUBKEY" | fold -w 64
        echo '-----END PUBLIC KEY-----'
    } > "$w/pub.pem"
    openssl dgst -sha256 -verify "$w/pub.pem" -signature "$sigfile" "$msg" >/dev/null 2>&1 && ok=0
    rm -rf "$w"
    return "$ok"
}

verify_signature() {
    if [ "$USE_FALLBACK" -eq 1 ]; then
        verify_fallback "$1" "${2%.minisig}.ecdsa"
    elif command -v minisign >/dev/null 2>&1; then
        minisign -V -P "$PUBKEY_LINE" -m "$1" -x "$2" >/dev/null 2>&1
    else
        verify_openssl "$1" "$2"
    fi
}

check_can_verify() {
    command -v minisign >/dev/null 2>&1 && return 0
    find_openssl >/dev/null 2>&1 && return 0
    if [ -n "$FALLBACK_PUBKEY" ] && command -v openssl >/dev/null 2>&1 && command -v fold >/dev/null 2>&1; then
        USE_FALLBACK=1
        return 0
    fi
    die "cannot verify the download: install minisign (brew install minisign) or OpenSSL (apt install openssl, brew install openssl), then run this again"
}

# The web UI is a separate, shared archive named in the same signed manifest. HQ finds it at
# ~/.local/share/agent-hq/web/dist without any configuration.
install_web() {
    local version="$1" manifest_url="$2" name want entries
    name="hq-web-$version.tar.gz"
    want="$(artifact_sha256 "$name" "$WORK/manifest.json")"
    if ! printf '%s' "$want" | grep -Eq '^[0-9a-f]{64}$'; then
        echo "note: release $version has no web UI archive; skipping it." >&2
        return 0
    fi
    say "Downloading the web UI"
    fetch "${manifest_url%/*}/$name" "$WORK/$name"
    [ "$(sha256_of "$WORK/$name")" = "$want" ] || die "checksum mismatch for $name"
    entries="$(tar -tzf "$WORK/$name")"
    if printf '%s\n' "$entries" | grep -Eq '(^|/)\.\.(/|$)|^/'; then
        die "$name contains unsafe paths"
    fi
    mkdir "$WORK/web"
    tar -xzf "$WORK/$name" -C "$WORK/web"
    [ -f "$WORK/web/index.html" ] || die "$name has no index.html"
    mkdir -p "$DATA_DIR/web"
    rm -rf "$DATA_DIR/web/dist.new"
    mv "$WORK/web" "$DATA_DIR/web/dist.new"
    rm -rf "$DATA_DIR/web/dist"
    mv "$DATA_DIR/web/dist.new" "$DATA_DIR/web/dist"
    say "Installed the web UI in $DATA_DIR/web/dist"
}

# The newest build of $CHANNEL, from its signed pointer and manifest. Sets version and
# manifest_url (locals of main) and leaves the manifest in $WORK. Arguments: platform release-url.
look_up() {
    local plat="$1" release="$2"
    local tail
    say "Looking up the $CHANNEL release for $plat"
    local pointer="$release/channel-$CHANNEL/channel-$CHANNEL.json"
    # Mac builds are published after the release, with a pointer of their own.
    case "$plat" in
        darwin-*)
            if published "$release/channel-$CHANNEL/channel-$CHANNEL-$plat.json"; then
                pointer="$release/channel-$CHANNEL/channel-$CHANNEL-$plat.json"
            fi
            ;;
    esac
    fetch "$pointer" "$WORK/channel.json"
    fetch "$pointer.minisig" "$WORK/channel.json.minisig"
    [ "$USE_FALLBACK" -eq 0 ] || fetch_fallback_signature "$pointer.ecdsa" "$WORK/channel.json.ecdsa"
    verify_signature "$WORK/channel.json" "$WORK/channel.json.minisig" || die "the channel pointer signature does not verify"
    [ "$(json_string channel "$WORK/channel.json")" = "$CHANNEL" ] || die "the channel pointer is for a different channel"

    version="$(json_string version "$WORK/channel.json")"
    manifest_url="$(json_string manifest_url "$WORK/channel.json")"
    printf '%s' "$version" | grep -Eq '^[A-Za-z0-9._+-]+$' || die "unexpected version in the channel pointer"
    case "$manifest_url" in "$release"/*) ;; *) die "the channel pointer points outside $release" ;; esac
    tail="${manifest_url#"$release"/}"
    case "$tail" in
        "" | *..* | *//* | *\\* | *\?* | *\#* | *@* | *%2[eEfF]* | *%5[cC]* | *%00*) die "the channel pointer URL looks unsafe" ;;
    esac

    fetch "$manifest_url" "$WORK/manifest.json"
    fetch "$manifest_url.minisig" "$WORK/manifest.json.minisig"
    [ "$USE_FALLBACK" -eq 0 ] || fetch_fallback_signature "$manifest_url.ecdsa" "$WORK/manifest.json.ecdsa"
    [ "$(sha256_of "$WORK/manifest.json")" = "$(json_string manifest_sha256 "$WORK/channel.json")" ] \
        || die "the manifest does not match the channel pointer"
    verify_signature "$WORK/manifest.json" "$WORK/manifest.json.minisig" || die "the manifest signature does not verify"
    [ "$(json_string version "$WORK/manifest.json")" = "$version" ] || die "the manifest version differs from the pointer"
}

# The build number of a version like 0.9.2-main.1940, or nothing.
build_number() {
    case "$1" in
        *-main.*) printf '%s' "${1##*-main.}" | grep -E '^[0-9]+$' || true ;;
    esac
}

# Whether version $1 is an older build than version $2. A version with no build number counts as not older.
older() {
    local a b
    a="$(build_number "$1")"
    b="$(build_number "$2")"
    [ -n "$a" ] && [ -n "$b" ] && [ "$a" -lt "$b" ]
}

main() {
    while [ $# -gt 0 ]; do
        case "$1" in
            --channel) [ $# -ge 2 ] || die "--channel needs a value"; CHANNEL="$2"; shift 2 ;;
            --prefix) [ $# -ge 2 ] || die "--prefix needs a value"; PREFIX="$2"; shift 2 ;;
            --no-web) WEB=0; shift ;;
            --web-only) WEB_ONLY=1; shift ;;
            --pair) PAIR=1; WEB=0; shift ;;
            --join) [ $# -ge 2 ] || die "--join needs the link from the phone"; JOIN="$2"; WEB=0; shift 2 ;;
            --at-least) [ $# -ge 2 ] || die "--at-least needs a version"; AT_LEAST="$2"; shift 2 ;;
            -h | --help) usage; exit 0 ;;
            *) die "unknown option: $1 (try --help)" ;;
        esac
    done
    [ "$PAIR" -eq 0 ] || [ "$WEB_ONLY" -eq 0 ] || die "--pair installs hq itself; it cannot be used with --web-only"
    if [ -n "$JOIN" ]; then
        [ "$PAIR" -eq 0 ] || die "use --join or --pair, not both"
        [ "$WEB_ONLY" -eq 0 ] || die "--join installs hq itself; it cannot be used with --web-only"
        case "$JOIN" in
            hqpair://* | hqpair1.*) ;;
            *) die "that is not a link from the phone: it starts with hqpair://. Copy the whole line again" ;;
        esac
    fi
    printf '%s' "$CHANNEL" | grep -Eq '^[A-Za-z0-9_.-]+$' || die "--channel must be a plain name"
    for tool in curl tar awk sed base64; do
        command -v "$tool" >/dev/null 2>&1 || die "$tool is required"
    done
    check_can_verify
    preflight

    local plat release name version manifest_url want url
    [ "$WEB_ONLY" -eq 0 ] || [ "$WEB" -eq 1 ] || die "--web-only and --no-web together install nothing"
    # The web UI archive is the same for every platform, so a source build on a machine with no
    # prebuilt binary (an Intel Mac) can still fetch it.
    if [ "$WEB_ONLY" -eq 1 ]; then plat="web UI"; else plat="$(platform)"; fi
    release="$BASE_URL/$REPO/releases/download"
    WORK="$(mktemp -d)"
    trap cleanup EXIT

    look_up "$plat" "$release"
    if [ -n "$AT_LEAST" ] && [ "$CHANNEL" = "stable" ] && older "$version" "$AT_LEAST"; then
        say "The stable release ($version) is older than your phone ($AT_LEAST), so this takes the main channel"
        CHANNEL="main"
        look_up "$plat" "$release"
    fi

    if [ "$WEB_ONLY" -eq 1 ]; then
        artifact_sha256 "hq-web-$version.tar.gz" "$WORK/manifest.json" | grep -Eq '^[0-9a-f]{64}$' \
            || die "release $version has no web UI archive"
        install_web "$version" "$manifest_url"
        echo "Start HQ with your own hq binary (hq start all, or hq web); it finds the UI in $DATA_DIR/web/dist."
        return 0
    fi

    name="hq-$version-$plat.tar.gz"
    want="$(artifact_sha256 "$name" "$WORK/manifest.json")"
    printf '%s' "$want" | grep -Eq '^[0-9a-f]{64}$' \
        || die "release $version has no $plat binary yet. Try --channel main, or build from source: https://github.com/$REPO#install-from-source"

    say "Verified $version. Downloading $name"
    url="${manifest_url%/*}/$name"
    fetch "$url" "$WORK/$name"
    [ "$(sha256_of "$WORK/$name")" = "$want" ] || die "checksum mismatch for $name"
    [ "$(tar -tzf "$WORK/$name" | sed 's|^\./||')" = "hq" ] || die "$name must contain exactly one file named hq"
    mkdir "$WORK/x"
    tar -xzf "$WORK/$name" -C "$WORK/x"
    [ -f "$WORK/x/hq" ] && [ ! -L "$WORK/x/hq" ] || die "$name does not contain a regular file named hq"
    chmod 755 "$WORK/x/hq"
    "$WORK/x/hq" --version | grep -qF "$version" || die "the downloaded binary does not report version $version (wrong glibc or platform?)"

    mkdir -p "$PREFIX"
    mv -f "$WORK/x/hq" "$PREFIX/.hq.new"
    mv -f "$PREFIX/.hq.new" "$PREFIX/hq"
    say "Installed $PREFIX/hq: $("$PREFIX/hq" --version)"

    [ "$WEB" -eq 0 ] || install_web "$version" "$manifest_url"

    if [ "$(uname -s)" = "Linux" ] && ! command -v bwrap >/dev/null 2>&1; then
        echo
        echo "note: the agent bash tool needs a sandbox. Install bubblewrap: sudo apt install bubblewrap"
    fi

    case ":$PATH:" in
        *":$PREFIX:"*) ;;
        *) echo; echo "Add $PREFIX to your PATH, for example: export PATH=\"$PREFIX:\$PATH\"" ;;
    esac
    warn_other_installs
    if [ -n "$JOIN" ]; then
        join_phone
        return 0
    fi
    if [ "$PAIR" -eq 1 ]; then
        pair_with_phone
        return 0
    fi
    cat <<NEXT

Next steps:
  hq install        scaffold your vault and config
  hq env            add an LLM API key (OpenRouter, Anthropic or Google)
  hq doctor         check the setup
  hq chat           talk to HQ, or: hq start all   (daemon, API and web UI at http://localhost:5678)

Always-on server with signed automatic updates: https://github.com/$REPO/blob/main/deploy/README.md
NEXT
}

# Joining types nothing here (the digits go into the phone), so it runs with no terminal too. With
# one, hq may ask a yes or no question after setup, and under `curl | bash` standard input is the script.
join_phone() {
    local input=/dev/null
    if { : </dev/tty; } 2>/dev/null; then input=/dev/tty; fi
    echo
    say "Joining this computer to your HQ"
    # An older release has no `hq join`; the longer form does the same without the check at the end.
    if "$PREFIX/hq" join --help >/dev/null 2>&1; then
        "$PREFIX/hq" join "$JOIN" <"$input" \
            || die "hq is installed, see above for what is left. A link works once: to try again, get a new line from the phone"
    else
        "$PREFIX/hq" bridge join "$JOIN" --setup <"$input" \
            || die "hq is installed but not joined. A link works once: get a new line from the phone and run it again"
    fi
}

# The pairing asks for six digits, and under `curl | bash` standard input is the script, so the
# terminal is opened for it. Without a terminal there is nobody to type them: say what to run.
pair_with_phone() {
    echo
    if ! { : </dev/tty; } 2>/dev/null; then
        echo "Installed. To pair with your phone, run in a terminal: $PREFIX/hq bridge pair --setup"
        return 0
    fi
    say "Setting this computer up for your phone. Open Helpers on the phone and tap Scan the code."
    "$PREFIX/hq" bridge pair --setup </dev/tty
}

main "$@"
