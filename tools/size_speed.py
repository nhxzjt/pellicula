import argparse
import filecmp
import json
import os
import shutil
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from hostile import must_work, run_limited

NO_MEMORY_LIMIT_MB = 1 << 20
LONGEST_RUN_S = 36_000


def measure(program, work, megabytes, version, preset):
    album = work / f"album-{megabytes}"
    video = work / f"video-{megabytes}-{version}.mp4"
    out = work / f"out-{megabytes}-{version}"
    encode = run_limited(
        [program, "encode", album.name, video.name, "-R", "key.txt.pub"]
        + ["--format", version, "-s", preset],
        work,
        NO_MEMORY_LIMIT_MB,
        LONGEST_RUN_S,
    )
    listed = run_limited(
        [program, "list", video.name, "-i", "key.txt"], work, NO_MEMORY_LIMIT_MB, LONGEST_RUN_S
    )
    decode = run_limited(
        [program, "decode", video.name, out.name, "-i", "key.txt"],
        work,
        NO_MEMORY_LIMIT_MB,
        LONGEST_RUN_S,
    )
    back = out / album.name / "data.bin"
    same = back.exists() and filecmp.cmp(album / "data.bin", back, shallow=False)
    size = video.stat().st_size if video.exists() else 0
    shutil.rmtree(out, ignore_errors=True)
    video.unlink(missing_ok=True)
    return {
        "megabytes": megabytes,
        "format": version,
        "preset": preset,
        "video_bytes": size,
        "video_over_input": round(size / (megabytes << 20), 2),
        "encode_s": encode["seconds"],
        "encode_peak_mb": encode["peak_mb"],
        "list_s": listed["seconds"],
        "decode_s": decode["seconds"],
        "decode_peak_mb": decode["peak_mb"],
        "exits": [encode["exit"], listed["exit"], decode["exit"]],
        "same_bytes_back": same,
    }


def main():
    asked = argparse.ArgumentParser()
    asked.add_argument("work")
    asked.add_argument("summary")
    asked.add_argument("--pellicula", required=True)
    asked.add_argument("--preset", default="balanced")
    asked.add_argument("--sizes", default="1,20,200")
    asked.add_argument("--formats", default="1,2")
    asked = asked.parse_args()

    work = Path(asked.work).resolve()
    work.mkdir(parents=True)
    program = str(Path(asked.pellicula).resolve())
    must_work([program, "keygen", "key.txt", "--classic"], work)
    rows = []
    for megabytes in (int(size) for size in asked.sizes.split(",")):
        album = work / f"album-{megabytes}"
        album.mkdir()
        with open(album / "data.bin", "wb") as data:
            for _ in range(megabytes):
                data.write(os.urandom(1 << 20))
        for version in asked.formats.split(","):
            rows.append(measure(program, work, megabytes, version, asked.preset))
            print(json.dumps(rows[-1]), flush=True)
            Path(asked.summary).write_text(json.dumps(rows, indent=1))
    sys.exit(0 if all(row["same_bytes_back"] for row in rows) else 1)


if __name__ == "__main__":
    main()
