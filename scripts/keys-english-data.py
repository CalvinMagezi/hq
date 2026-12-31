#!/usr/bin/env python3
"""Make HQ Keys' English data files from the SymSpell frequency dictionaries.

    pip download --no-deps symspellpy   # or take the two .txt files from the SymSpell repository (MIT)
    python3 -I scripts/keys-english-data.py <folder holding the two .txt files>

It writes, under apps/android/keys/src/main/res/raw/:
  pairs_en.bin  which of the keyboard's words follows which (ids are ranks in words_en.txt)
  rare_en.bin   a Bloom filter of real English words too rare for words_en.txt, so they are not "corrected"

Run it again whenever words_en.txt changes, or the ids in pairs_en.bin stop matching.
"""
import math
import pathlib
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORDS = ROOT / "apps/android/lexicon/src/main/res/raw/words_en.txt"
OUT = ROOT / "apps/android/keys/src/main/res/raw"
BITS_PER_WORD = 12
HASHES = 8


def fnv(word, seed):
    h = seed
    for byte in word.encode("ascii"):
        h = ((h ^ byte) * 0x01000193) & 0xFFFFFFFF
    return h


def packed(data):
    """Seven bits to a byte with the top bit set, so no byte is ASCII. Raw bytes spell things by chance (an
    address, a path), and the personal-data scan reads every tracked file."""
    bits = int.from_bytes(data, "big")
    length = (len(data) * 8 + 6) // 7
    bits <<= length * 7 - len(data) * 8
    text = format(bits, "b").zfill(length * 7)
    return bytes(0x80 | int(text[i : i + 7], 2) for i in range(0, length * 7, 7))


def rows(path):
    for line in path.read_text(encoding="utf-8-sig").split("\n"):
        if line:
            yield line.split()


def main(source):
    words = [w for w in WORDS.read_text().split("\n") if w]
    ids = {w: i for i, w in enumerate(words)}
    counts = {w: int(c) for w, c in rows(source / "frequency_dictionary_en_82_765.txt")}
    total = sum(counts.values())

    pairs = []
    for first, second, count in rows(source / "frequency_bigramdictionary_en_243_342.txt"):
        a, b = first.lower(), second.lower()
        if a in ids and b in ids and a in counts and b in counts:
            lift = math.log((int(count) / counts[a]) / (counts[b] / total))
            if lift > 1.0:
                pairs.append((ids[a], ids[b], round(min(lift, 12.0) * 20)))
    pairs.sort()
    table = struct.pack(">I", len(pairs)) + b"".join(struct.pack(">HHB", *pair) for pair in pairs)
    (OUT / "pairs_en.bin").write_bytes(packed(table))

    rare = [w for w in counts if w not in ids and w.isascii() and w.isalpha() and w.islower()]
    size = (len(rare) * BITS_PER_WORD + 7) // 8 * 8
    bits = bytearray(size // 8)
    for word in rare:
        one, two = fnv(word, 0x811C9DC5), fnv(word, 0x2166F0A1) | 1
        for i in range(HASHES):
            bit = ((one + i * two) & 0xFFFFFFFF) % size
            bits[bit // 8] |= 1 << (bit % 8)
    (OUT / "rare_en.bin").write_bytes(packed(struct.pack(">IB", size, HASHES) + bits))

    print(f"{len(pairs)} pairs, {len(rare)} rare words in {len(bits)} bytes")


if __name__ == "__main__":
    main(pathlib.Path(sys.argv[1]))
