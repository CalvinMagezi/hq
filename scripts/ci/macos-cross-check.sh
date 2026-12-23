#!/usr/bin/env bash
# Compile-checks the macOS build of the CLI on Linux, with zig standing in for Apple's C compiler.
#
# It finds what a Mac would find at compile time: a Linux-only call in shared code, or Mac-only code
# broken by a shared change. It does not link or run anything; the macOS runner job in ci.yml does.
#
# Needs: the two Apple targets (rustup target add aarch64-apple-darwin x86_64-apple-darwin) and zig
# (pip install --require-hashes -r scripts/ci/ziglang-requirements.txt). ZIG_PYTHON names the python
# that has it.
#
# Run: ZIG_PYTHON=<venv>/bin/python bash scripts/ci/macos-cross-check.sh
set -euo pipefail

cd "$(dirname "$0")/../.."
zig_python=${ZIG_PYTHON:-python3}
"$zig_python" -m ziglang version > /dev/null

tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT

# cc-rs speaks clang to an Apple target. zig takes its own -target, so the clang spellings go.
compiler() {
    local file=$tools/cc-$1
    cat > "$file" <<WRAPPER
#!/usr/bin/env bash
args=()
skip=
for a in "\$@"; do
    if [ -n "\$skip" ]; then skip=; continue; fi
    case "\$a" in
        --target=*) ;;
        -arch | -isysroot) skip=1 ;;
        *) args+=("\$a") ;;
    esac
done
exec "$zig_python" -m ziglang cc -target "$1-macos" "\${args[@]}"
WRAPPER
    chmod +x "$file"
    echo "$file"
}

cat > "$tools/ar" <<WRAPPER
#!/usr/bin/env bash
exec "$zig_python" -m ziglang ar "\$@"
WRAPPER
chmod +x "$tools/ar"

CC_aarch64_apple_darwin=$(compiler aarch64)
CC_x86_64_apple_darwin=$(compiler x86_64)
export CC_aarch64_apple_darwin CC_x86_64_apple_darwin
export CXX_aarch64_apple_darwin=$CC_aarch64_apple_darwin CXX_x86_64_apple_darwin=$CC_x86_64_apple_darwin
export AR_aarch64_apple_darwin=$tools/ar AR_x86_64_apple_darwin=$tools/ar

# The same three builds the macOS runner and the release make.
cargo check -p hq-cli --all-targets --locked --target aarch64-apple-darwin
cargo check -p hq-cli --all-targets --features tunnel --locked --target aarch64-apple-darwin
cargo check -p hq-cli --locked --target x86_64-apple-darwin
