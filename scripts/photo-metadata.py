#!/usr/bin/env python3
"""Says whether a picture or a video tells where, by whom or on what it was taken.

    photo-metadata.py FILE     exit 0: nothing, exit 1: it does

Reads the Exif block of a JPEG, PNG, WebP or TIFF (GPS, camera maker and model, serial numbers,
owner name) and the place a phone writes into a video. It prints which kinds it found, never the
values. No dependency outside the standard library.
"""

import struct
import sys

# IFD0 and Exif tags that name a place, a device or a person.
TAGS = {
    0x8825: "GPS place",
    0x010F: "camera maker",
    0x0110: "camera model",
    0xA430: "owner name",
    0xA431: "camera serial number",
    0xA435: "lens serial number",
}
EXIF_IFD = 0x8769
VIDEO_MARKS = {
    b"com.apple.quicktime.location": "GPS place",
    b"com.apple.quicktime.model": "camera model",
    b"\xa9xyz": "GPS place",
}


def tiff_kinds(data):
    order = {b"II*\0": "<", b"MM\0*": ">"}.get(data[:4])
    if not order:
        return set()
    kinds, todo, seen = set(), [struct.unpack_from(order + "I", data, 4)[0]], set()
    while todo:
        at = todo.pop()
        if at in seen or at + 2 > len(data):
            continue
        seen.add(at)
        for i in range(struct.unpack_from(order + "H", data, at)[0]):
            entry = at + 2 + 12 * i
            if entry + 12 > len(data):
                break
            tag, _, _, value = struct.unpack_from(order + "HHII", data, entry)
            if tag in TAGS:
                kinds.add(TAGS[tag])
            elif tag == EXIF_IFD:
                todo.append(value)
    return kinds


def kinds_in(data):
    if data[:4] in (b"II*\0", b"MM\0*"):
        return tiff_kinds(data)
    if data[4:8] == b"ftyp":
        return {kind for mark, kind in VIDEO_MARKS.items() if mark in data}
    kinds = set()
    # The block sits under this mark in a JPEG and most WebP files, and under eXIf in a PNG.
    for mark in (b"Exif\0\0", b"eXIf", b"EXIF"):
        at = data.find(mark)
        while at >= 0:
            start = at + len(mark)
            if mark == b"EXIF":
                start += 4  # the RIFF chunk's length
            try:
                kinds |= tiff_kinds(data[start:])
            except struct.error:
                pass
            at = data.find(mark, at + 1)
    return kinds


def main():
    with open(sys.argv[1], "rb") as f:
        kinds = kinds_in(f.read())
    if kinds:
        print("  holds: " + ", ".join(sorted(kinds)), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
