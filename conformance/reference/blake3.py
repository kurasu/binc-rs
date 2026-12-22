"""BLAKE3 in plain Python, written from its specification. It is slow, and only meant for small files."""

import struct

START = (0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19)
PERMUTATION = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
COLUMNS = (0, 4, 8, 12), (1, 5, 9, 13), (2, 6, 10, 14), (3, 7, 11, 15)
DIAGONALS = (0, 5, 10, 15), (1, 6, 11, 12), (2, 7, 8, 13), (3, 4, 9, 14)
FIRST_BLOCK, LAST_BLOCK, PARENT, ROOT = 1, 2, 4, 8
CHUNK = 1024
MASK = 0xFFFFFFFF


def rotate(x, count):
    return (x >> count | x << 32 - count) & MASK


def compress(state, block, chunk, flags):
    words = struct.unpack("<16I", block.ljust(64, b"\0"))
    v = [*state, *START[:4], chunk & MASK, chunk >> 32, len(block), flags]
    for _ in range(7):
        for i, (a, b, c, d) in enumerate(COLUMNS + DIAGONALS):
            for word, first, second in ((words[2 * i], 16, 12), (words[2 * i + 1], 8, 7)):
                v[a] = (v[a] + v[b] + word) & MASK
                v[d] = rotate(v[d] ^ v[a], first)
                v[c] = (v[c] + v[d]) & MASK
                v[b] = rotate(v[b] ^ v[c], second)
        words = [words[i] for i in PERMUTATION]
    return [v[i] ^ v[i + 8] for i in range(8)]


def tree(data, chunk, root):
    """The state after some data, which starts with the chunk of this number. `root` is a flag for the last step."""
    if len(data) <= CHUNK:
        blocks = [data[i : i + 64] for i in range(0, len(data), 64)] or [b""]
        state = START
        for i, block in enumerate(blocks):
            flags = FIRST_BLOCK if i == 0 else 0
            if i == len(blocks) - 1:
                flags |= LAST_BLOCK | root
            state = compress(state, block, chunk, flags)
        return state
    # The left side has the largest power of two of chunks that leaves something for the right one
    left = CHUNK
    while left * 2 < len(data):
        left *= 2
    states = tree(data[:left], chunk, 0) + tree(data[left:], chunk + left // CHUNK, 0)
    return compress(START, struct.pack("<16I", *states), 0, PARENT | root)


def blake3(data):
    return struct.pack("<8I", *tree(data, 0, ROOT))
