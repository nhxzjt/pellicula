import argparse
import ctypes
import json
import os
import random
import shutil
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path

JOB_MEMORY_LIMIT = 0x200
JOB_KILL_ON_CLOSE = 0x2000
JOB_ACCOUNTING = 1
JOB_EXTENDED_LIMITS = 9
PROCESS_ALL_ACCESS = 0x1F0FFF
PANIC_EXIT = 101

windows = ctypes.WinDLL("kernel32", use_last_error=True)
windows.CreateJobObjectW.restype = wintypes.HANDLE
windows.OpenProcess.restype = wintypes.HANDLE


class BasicLimits(ctypes.Structure):
    _fields_ = [
        ("PerProcessUserTimeLimit", ctypes.c_int64),
        ("PerJobUserTimeLimit", ctypes.c_int64),
        ("LimitFlags", wintypes.DWORD),
        ("MinimumWorkingSetSize", ctypes.c_size_t),
        ("MaximumWorkingSetSize", ctypes.c_size_t),
        ("ActiveProcessLimit", wintypes.DWORD),
        ("Affinity", ctypes.c_size_t),
        ("PriorityClass", wintypes.DWORD),
        ("SchedulingClass", wintypes.DWORD),
    ]


class IoCounters(ctypes.Structure):
    _fields_ = [
        (name, ctypes.c_uint64)
        for name in ("ReadOps", "WriteOps", "OtherOps", "ReadBytes", "WriteBytes", "OtherBytes")
    ]


class ExtendedLimits(ctypes.Structure):
    _fields_ = [
        ("Basic", BasicLimits),
        ("Io", IoCounters),
        ("ProcessMemoryLimit", ctypes.c_size_t),
        ("JobMemoryLimit", ctypes.c_size_t),
        ("PeakProcessMemoryUsed", ctypes.c_size_t),
        ("PeakJobMemoryUsed", ctypes.c_size_t),
    ]


class Accounting(ctypes.Structure):
    _fields_ = [
        ("TotalUserTime", ctypes.c_int64),
        ("TotalKernelTime", ctypes.c_int64),
        ("ThisPeriodTotalUserTime", ctypes.c_int64),
        ("ThisPeriodTotalKernelTime", ctypes.c_int64),
        ("TotalPageFaultCount", wintypes.DWORD),
        ("TotalProcesses", wintypes.DWORD),
        ("ActiveProcesses", wintypes.DWORD),
        ("TotalTerminatedProcesses", wintypes.DWORD),
    ]


def ask_job(job, kind, answer):
    windows.QueryInformationJobObject(job, kind, ctypes.byref(answer), ctypes.sizeof(answer), None)
    return answer


def run_limited(command, folder, memory_mb, seconds):
    job = windows.CreateJobObjectW(None, None)
    limits = ExtendedLimits()
    limits.Basic.LimitFlags = JOB_MEMORY_LIMIT | JOB_KILL_ON_CLOSE
    limits.JobMemoryLimit = memory_mb << 20
    windows.SetInformationJobObject(
        job, JOB_EXTENDED_LIMITS, ctypes.byref(limits), ctypes.sizeof(limits)
    )
    started = time.time()
    child = subprocess.Popen(
        command,
        cwd=folder,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    handle = windows.OpenProcess(PROCESS_ALL_ACCESS, False, child.pid)
    windows.AssignProcessToJobObject(job, handle)
    try:
        said = child.communicate(timeout=seconds)[1]
        code = child.returncode
    except subprocess.TimeoutExpired:
        child.kill()
        child.communicate()
        said, code = b"", None
    took = time.time() - started
    while time.time() - started < seconds + 30:
        if ask_job(job, JOB_ACCOUNTING, Accounting()).ActiveProcesses == 0:
            break
        time.sleep(0.05)
    helpers_gone_after = time.time() - started - took
    peak = ask_job(job, JOB_EXTENDED_LIMITS, ExtendedLimits()).PeakJobMemoryUsed / (1 << 20)
    windows.TerminateJobObject(job, 1)
    windows.CloseHandle(handle)
    windows.CloseHandle(job)
    return {
        "exit": code,
        "seconds": round(took, 2),
        "peak_mb": round(peak, 1),
        "helpers_gone_after_s": round(helpers_gone_after, 2),
        "said": said.decode(errors="replace")[-300:],
    }


def must_work(command, folder):
    done = subprocess.run(
        command, cwd=folder, capture_output=True, text=True, stdin=subprocess.DEVNULL
    )
    if done.returncode:
        sys.exit(f"{command}: {done.stderr[-500:]}")


def damaged(source, rng, count):
    data = source.read_bytes()
    size = len(data)
    yield "empty", b""
    for share in (0.001, 0.01, 0.1, 0.5, 0.9, 0.999):
        yield f"cut-{share}", data[: max(1, int(size * share))]
    regions = {
        "front": (0, min(4096, size)),
        "tail": (max(0, size - 8192), size),
        "any": (0, size),
    }
    for number in range(count):
        copy = bytearray(data)
        region = rng.choice(list(regions))
        low, high = regions[region]
        for _ in range(rng.choice([1, 8, 64])):
            start = rng.randrange(low, high)
            change = rng.choice(["flip", "zero", "ones", "random"])
            for at in range(start, min(size, start + rng.choice([1, 4, 64, 1024]))):
                copy[at] = {
                    "flip": copy[at] ^ 0xFF,
                    "zero": 0,
                    "ones": 0xFF,
                    "random": rng.randrange(256),
                }[change]
        yield f"changed-{number}-{region}", bytes(copy)


def make_inputs(work, program, rng, count):
    album = work / "album"
    album.mkdir()
    for number in range(4):
        length = 30_000 + number * 9_000
        (album / f"f{number}.bin").write_bytes(rng.randbytes(length))
    (album / "t.txt").write_text("hello\n" * 2000)
    must_work([program, "keygen", "key.txt", "--classic"], work)
    inputs = []
    for version in ("1", "2"):
        whole = work / f"whole-{version}.mp4"
        must_work(
            [program, "encode", "album", whole.name, "-R", "key.txt.pub"]
            + ["--format", version, "-s", "fast"],
            work,
        )
        inputs.append(whole)
        for name, data in damaged(whole, rng, count):
            path = work / f"format{version}-{name}.mp4"
            path.write_bytes(data)
            inputs.append(path)
    for number, length in enumerate((0, 1, 16, 4096, 1 << 20)):
        path = work / f"random-{number}.mp4"
        path.write_bytes(rng.randbytes(length))
        inputs.append(path)
    text = work / "text.mp4"
    text.write_text("not a video at all\n" * 50)
    return inputs + [text]


def main():
    asked = argparse.ArgumentParser()
    asked.add_argument("work")
    asked.add_argument("summary")
    asked.add_argument("--pellicula", required=True)
    asked.add_argument("--memory-mb", type=int, default=1024)
    asked.add_argument("--seconds", type=int, default=120)
    asked.add_argument("--changed", type=int, default=40)
    asked.add_argument("--seed", type=int, default=3)
    asked = asked.parse_args()

    work = Path(asked.work).resolve()
    work.mkdir(parents=True)
    program = str(Path(asked.pellicula).resolve())
    rng = random.Random(asked.seed)
    runs = []
    for path in make_inputs(work, program, rng, asked.changed):
        out = f"out-{path.stem}"
        for command in (
            ["list", path.name, "-i", "key.txt"],
            ["verify", path.name],
            ["decode", path.name, out, "-i", "key.txt"],
        ):
            run = run_limited([program, *command], work, asked.memory_mb, asked.seconds)
            runs.append({"input": path.name, "command": command[0], **run})
        shutil.rmtree(work / out, ignore_errors=True)

    failed = [run for run in runs if run["exit"] not in (0, 1)]
    whole = [run for run in runs if run["input"].startswith("whole-")]
    summary = {
        "runs": len(runs),
        "memory_limit_mb": asked.memory_mb,
        "time_limit_s": asked.seconds,
        "panics": sum(run["exit"] == PANIC_EXIT for run in failed),
        "timeouts": sum(run["exit"] is None for run in failed),
        "other_failures": sum(run["exit"] not in (PANIC_EXIT, None) for run in failed),
        "undamaged_videos_all_read": all(run["exit"] == 0 for run in whole),
        "max_peak_mb": max(run["peak_mb"] for run in runs),
        "max_seconds": max(run["seconds"] for run in runs),
        "exit_0": sum(run["exit"] == 0 for run in runs),
        "exit_1": sum(run["exit"] == 1 for run in runs),
    }
    Path(asked.summary).write_text(json.dumps({**summary, "failed": failed}, indent=1))
    print(json.dumps(summary))
    sys.exit(1 if failed or not summary["undamaged_videos_all_read"] else 0)


if __name__ == "__main__":
    main()
