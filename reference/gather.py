import argparse
import hashlib
import os
import pathlib
import struct
import subprocess
import tempfile

import pyrage

from decode2 import extract, inv, mul

HEAD, PAGE, SUM = 4096, 3072, 32


def read_head(share):
    for raw in (share[:HEAD], share[-HEAD:]):
        body, total = raw[PAGE:-SUM], raw[-SUM:]
        if hashlib.sha256(body).digest() == total and body.startswith(b"PLSHARE1"):
            fields = struct.unpack_from(">16sBBBBIQQH", body, 8)
            at = 8 + struct.calcsize(">16sBBBBIQQH")
            return (*fields, body[at : at + fields[-1]])
    raise SystemExit("not a share, or its header is damaged twice")


def weights(points, at):
    out = []
    for x in points:
        value = 1
        for y in points:
            if y != x:
                value = mul(value, mul(at ^ y, inv(x ^ y)))
        out.append(value)
    return out


def matrix_row(need, share):
    if share < need:
        return [int(share == j) for j in range(need)]
    return [mul(need ^ j, inv(share ^ j)) for j in range(need)]


def solve(rows, blocks):
    rows, blocks = [list(r) for r in rows], [bytearray(b) for b in blocks]
    n = len(rows)
    for c in range(n):
        p = next(r for r in range(c, n) if rows[r][c])
        rows[c], rows[p], blocks[c], blocks[p] = rows[p], rows[c], blocks[p], blocks[c]
        scale(rows[c], blocks[c], inv(rows[c][c]))
        for r in range(n):
            if r != c and rows[r][c]:
                f = rows[r][c]
                rows[r] = [a ^ mul(f, b) for a, b in zip(rows[r], rows[c])]
                table = bytes(mul(f, v) for v in range(256))
                times = blocks[c].translate(table)
                whole = int.from_bytes(blocks[r], "big") ^ int.from_bytes(times, "big")
                blocks[r] = bytearray(whole.to_bytes(len(times), "big"))
    return blocks


def scale(row, block, factor):
    row[:] = [mul(factor, a) for a in row]
    block[:] = block.translate(bytes(mul(factor, v) for v in range(256)))


def join(paths):
    shares = {}
    for path in paths:
        raw = path.read_bytes()
        head = read_head(raw)
        shares[head[1]] = (head, raw)
    name, _, need, total, _, block, length, _, _, _ = next(iter(shares.values()))[0]
    if len(shares) < need:
        raise SystemExit(f"{len(shares)} of the {need} shares needed are here")
    out, at, stretch = bytearray(), HEAD, 0
    while len(out) < length:
        size = min(block, -(-(length - len(out)) // need))
        good = {}
        for number, (_, raw) in sorted(shares.items()):
            data = raw[at : at + size]
            sums = raw[at + size : at + size + total * SUM]
            seal = raw[at + size + total * SUM : at + size + (total + 1) * SUM]
            whole = hashlib.sha256(name + struct.pack(">Q", stretch) + sums).digest() == seal
            own = sums[number * SUM : (number + 1) * SUM]
            if whole and hashlib.sha256(data).digest() == own and len(good) < need:
                good[number] = data
        if len(good) < need:
            raise SystemExit(f"stretch {stretch + 1} is lost")
        data = solve([matrix_row(need, n) for n in good], list(good.values()))
        out += b"".join(data)[: length - len(out)]
        at += size + (total + 1) * SUM
        stretch += 1
    used = sorted(shares.items())[:need]
    share_of_zero = weights([number + 1 for number, _ in used], 0)
    key = bytearray(len(used[0][1][0][-1]))
    for factor, (_, (head, _)) in zip(share_of_zero, used):
        key = bytearray(a ^ mul(factor, b) for a, b in zip(key, head[-1]))
    return name, bytes(out), bytes(key)


def open_with_key(sealed, key):
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "key")
        with open(os.open(path, os.O_WRONLY | os.O_CREAT, 0o600), "wb") as file:
            file.write(key + b"\n")
        done = subprocess.run(["age", "-d", "-i", path], input=sealed, capture_output=True)
        if done.returncode:
            raise SystemExit(done.stderr.decode())
        return done.stdout


def main():
    options = argparse.ArgumentParser()
    options.add_argument("paths", nargs="+", help="PLACE [PLACE ...] OUTPUT_DIR")
    options.add_argument("--passphrase-file")
    given = options.parse_args()
    files = []
    for place in map(pathlib.Path, given.paths[:-1]):
        files += sorted(place.glob("*.share")) if place.is_dir() else [place]
    name, sealed, key = join(files)
    if key:
        plain = open_with_key(sealed, key)
    else:
        password = pathlib.Path(given.passphrase_file).read_text().strip()
        plain = pyrage.passphrase.decrypt(sealed, password)
    print(extract(plain, name[:8], pathlib.Path(given.paths[-1])), "entries")


if __name__ == "__main__":
    main()
