# Shared by package.sh and platform-release.sh. Sourced, not run; the caller defines die().

# A label that disagrees with the file would ship, say, an arm64 build as x86_64, and the
# updater would install it on hosts that cannot run it. Check the executable header instead.
hex_at() { od -An -tx1 -j "$2" -N "$3" "$1" | tr -d ' \n'; }
check_binary() {
    local platform=$1 path=$2 magic want_machine=""
    magic=$(hex_at "$path" 0 4)
    case "$platform" in
        linux-*)
            [ "$magic" = "7f454c46" ] || die "$path is not an ELF file but is labelled $platform"
            # ELF64 little-endian, then e_machine at offset 18 (0x3e x86-64, 0xb7 aarch64).
            [ "$(hex_at "$path" 4 1)" = "02" ] && [ "$(hex_at "$path" 5 1)" = "01" ] ||
                die "$path is not a 64-bit little-endian ELF file"
            case "$platform" in
                linux-x86_64) want_machine="3e00" ;;
                linux-aarch64) want_machine="b700" ;;
            esac
            [ "$(hex_at "$path" 18 2)" = "$want_machine" ] || die "$path has the wrong CPU for $platform (ELF e_machine $(hex_at "$path" 18 2))"
            ;;
        darwin-*)
            [ "$magic" = "cffaedfe" ] || die "$path is not a 64-bit Mach-O file but is labelled $platform"
            # cputype at offset 4: 0x0100000c arm64, 0x01000007 x86_64 (little-endian bytes).
            case "$platform" in
                darwin-aarch64) want_machine="0c000001" ;;
                darwin-x86_64) want_machine="07000001" ;;
            esac
            [ "$(hex_at "$path" 4 4)" = "$want_machine" ] || die "$path has the wrong CPU for $platform (Mach-O cputype $(hex_at "$path" 4 4))"
            ;;
    esac
}

sha256() {
    if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
size() { wc -c < "$1" | tr -d ' '; }

# pack_hq BINARY STAGE_DIR OUT_TARBALL: a tarball holding exactly `hq`. Fixed owner, sorted names
# and a zeroed mtime keep it reproducible for a given input.
tar_flags=(--sort=name --owner=0 --group=0 --numeric-owner --mtime=@0)
if ! tar --version 2>/dev/null | grep -q GNU; then tar_flags=(--uid 0 --gid 0); fi
pack_hq() {
    rm -f "$2/hq"
    install -m 755 "$1" "$2/hq"
    (cd "$2" && tar "${tar_flags[@]}" -czf "$3" hq)
}
