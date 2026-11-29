"""Measure the release host and its ready workers on macOS, one state at a time."""
import argparse
import ctypes as ct
import os
from pathlib import Path
import signal
import statistics
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "dist/MacPack.app/Contents/MacOS/MacPack"
STATES = {"off": (), "joule": ("joule",), "wheel": ("wheel",), "fan": ("fan",),
          "joule-fan": ("joule", "fan"), "all": ("joule", "wheel", "fan")}
READY = {"joule": "Joule: ready", "wheel": "WheelGlide: ready", "fan": "Fan Control: ready Default"}


class Usage(ct.Structure):
    _fields_ = [("uuid", ct.c_byte * 16)] + [
        (name, ct.c_uint64) for name in
        "user system idle_wakes irq_wakes pageins wired rss footprint start exit child_user child_sys child_idle child_irq child_pageins child_elapsed".split()
    ]


def sample(pids):
    lib = ct.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    values = []
    for pid in pids:
        usage = Usage()
        if lib.proc_pid_rusage(pid, 1, ct.byref(usage)):
            raise OSError(ct.get_errno(), f"Unable to sample PID {pid}")
        values.append(usage)
    return (sum(v.footprint for v in values) / 2**20,
            sum(v.user + v.system + v.child_user + v.child_sys for v in values),
            sum(v.irq_wakes + v.child_irq for v in values))


def workers(pid):
    rows = subprocess.check_output(["ps", "-axo", "pid=,ppid=,comm="], text=True)
    return sorted(int(cols[0]) for row in rows.splitlines()
                  if len(cols := row.split(None, 2)) == 3 and int(cols[1]) == pid)


def measure(state, seconds):
    args = STATES[state]
    def host_pid():
        rows=subprocess.check_output(["ps","-axo","pid=,comm="],text=True)
        return next((int(parts[0]) for line in rows.splitlines()
                     if len(parts:=line.split(None,1))==2 and parts[1]==str(APP)),None)

    if host_pid():
        raise RuntimeError("Quit the running MacPack before benchmarking")
    with tempfile.NamedTemporaryFile(mode="w+") as log:
        subprocess.run(["open","-g","-a",str(APP.parents[2]),"--stderr",log.name,
                        "--env","MACPACK_TRACE=1","--args",*("--"+u for u in args)],check=True)
        for _ in range(50):
            pid=host_pid()
            if pid:break
            time.sleep(0.1)
        else: raise RuntimeError("MacPack did not launch")

        try:
            time.sleep(12)
            log.seek(0)
            trace = log.read()
            direct = workers(pid)
            if any(READY[u] not in trace for u in args) or len(direct) != len([u for u in args if u != "fan"]):
                raise RuntimeError(f"{state} did not reach requested state: {trace.strip()}")
            pids = [pid, *direct]
            first_by_pid = {key:sample([key]) for key in pids}
            samples = [sample(pids)]
            then = time.monotonic()
            for _ in range(seconds):
                time.sleep(1)
                samples.append(sample(pids))
            elapsed = time.monotonic() - then
            if workers(pid) != direct:
                raise RuntimeError("Worker set changed during sampling")
            clocks = (ct.c_uint32 * 2)()
            ct.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ct.byref(clocks))
            cpu = (samples[-1][1] - samples[0][1]) * clocks[0] / clocks[1] / 1e9
            wakes = (samples[-1][2] - samples[0][2]) / elapsed
            print(f"{state}: {len(pids)} {'process' if len(pids)==1 else 'processes'}, {statistics.median(s[0] for s in samples):.2f} MiB, "
                  f"{100*cpu/elapsed:.3f}% of one core, {wakes:.2f} interrupt wakeups/s", flush=True)
            for key, first in first_by_pid.items():
                last = sample([key])
                name = Path(subprocess.check_output(["ps","-p",str(key),"-o","comm="],text=True).strip()).name
                cpu_percent = (last[1]-first[1])*clocks[0]/clocks[1]/1e9*100/elapsed
                print(f"  {name}: {last[0]:.2f} MiB at end, {cpu_percent:.3f}% CPU",flush=True)
        finally:
            if host_pid()==pid:
                os.kill(pid,signal.SIGTERM)
                for _ in range(100):
                    if host_pid()!=pid:break
                    time.sleep(0.1)
                else: raise RuntimeError("MacPack shutdown timed out")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("states", choices=list(STATES), nargs="+")
    parser.add_argument("--seconds", type=int, default=45)
    args = parser.parse_args()
    for state in args.states:
        measure(state, args.seconds)
