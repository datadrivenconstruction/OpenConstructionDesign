# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Throwaway: runs a test binary again and again, and shows every thread of a crash."""
import glob, os, re, subprocess, threading, time

BIN, SIDE, TMP = os.environ["BIN"], os.environ["SIDE"], os.environ["RUNNER_TEMP"]
START = int(os.environ["JOB_START"])
OUT = TMP + "/out"
SUSPECTS = ["cascades_keep_the_frame_time_within_budget", "edges_of_a_visible_block_are_unbroken",
            "frame_with_edges_costs_a_bounded_ratio", "hidden_edges_that_leave_early_change_no_pixel"]
ENV = dict(os.environ, CARGO_MANIFEST_DIR=os.getcwd(), CARGO_PKG_NAME="ddc-render", RUST_BACKTRACE="1")
names = [l[:-6] for l in subprocess.run([BIN, "--list"], capture_output=True, text=True, env=ENV).stdout.splitlines()
         if l.endswith(": test")]
print(f"TESTS {SIDE} {len(names)}")
low = [1 << 40]


def watch():
    while True:
        m = int(re.search(r"MemAvailable:\s+(\d+)", open("/proc/meminfo").read()).group(1)) // 1024
        low[0] = min(low[0], m)
        time.sleep(0.5)


threading.Thread(target=watch, daemon=True).start()


def gdb(core, log, net):
    env = dict(os.environ)
    if net:
        env["DEBUGINFOD_URLS"] = "https://debuginfod.ubuntu.com"
    cmd = ["gdb", "-q", "-batch", "-ex", f"set debuginfod enabled {'on' if net else 'off'}", "-ex", "set pagination off",
           "-ex", "set width 0", "-ex", "p $_siginfo._sifields._sigfault", "-ex", "p $_siginfo.si_code", "-ex", "bt 60",
           "-ex", "info registers", "-ex", "x/6i $pc", "-ex", "info threads", "-ex", "thread apply all bt 60",
           "-ex", "info sharedlibrary", BIN, core]
    with open(log, "w") as f:
        try:
            return subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT, env=env, timeout=420).returncode == 0
        except subprocess.TimeoutExpired:
            return False


def run(kind, i, args):
    log = f"{OUT}/{kind}_{i}.txt"
    low[0] = 1 << 40
    t = time.time()
    with open(log, "w") as f:
        p = subprocess.Popen([BIN, *args], stdout=f, stderr=subprocess.STDOUT, env=ENV)
        stop = threading.Timer(2400 if kind == "suite" else 300, p.terminate)
        stop.start()
        _, status, use = os.wait4(p.pid, 0)
        stop.cancel()
    p.returncode = rc = os.waitstatus_to_exitcode(status)
    text = open(log, errors="replace").read()
    done = set(re.findall(r"^test (\S+)(?: - should panic)? \.\.\. ", text, re.M))
    res = re.findall(r"^test result: .*", text, re.M)
    failed = re.findall(r"^test (\S+) \.\.\. FAILED", text, re.M)
    print(f"RUN {SIDE} {kind} {i} exit {rc} {time.time() - t:.0f} s peak {use.ru_maxrss // 1024} MB "
          f"free at least {low[0]} MB finished {len(done)} {res} failed {failed}")
    for l in re.findall(r"^STRESS .*", text, re.M)[-1:]:
        print(l)
    # -15: stopped here after a hang, no crash
    if rc < 0 and rc != -15:
        bt = f"{OUT}/{kind}_{i}_gdb.txt"
        for c in glob.glob(TMP + "/cores/core*"):
            print(f"CORE {os.path.getsize(c) >> 20} MB")
            if not gdb(c, bt, True):
                gdb(c, bt + ".offline.txt", False)
            os.remove(c)
        if os.path.exists(bt):
            b = open(bt, errors="replace").read()
            print("OPEN", sorted(n for n in set(names) - done if n.split("::")[-1] + " " in b or n.split("::")[-1] + "::" in b))
            print(b[:7000])
        print(subprocess.run("sudo dmesg | tail -n 5", shell=True, capture_output=True, text=True).stdout)
    return rc < 0 and rc != -15


def left():
    return START + 60 * 60 - time.time()


PHASES = ["free", "create", "cross", "drop"]
crashed = {k: [0, 0] for k in ["suite", *PHASES]}
opened = dict.fromkeys(PHASES, 0)


def many(kind, args, reserve):
    took = 0
    while crashed[kind][1] == 0 or left() > took + reserve:
        t = time.time()
        crashed[kind][0] += run(kind, crashed[kind][1] + 1, args)
        crashed[kind][1] += 1
        took = max(took, time.time() - t)


if os.environ["MODE"] == "full":
    many("suite", [], 0)
else:
    todo = list(PHASES)
    while todo and left() > 200:
        k = todo.pop(0)
        ENV["STRESS_PHASE"] = k
        n = crashed[k][1] + 1
        crashed[k][0] += run(k, n, ["device_stress", "--nocapture"])
        crashed[k][1] = n
        got = re.findall(r"^STRESS (\d+) ", open(f"{OUT}/{k}_{n}.txt", errors="replace").read(), re.M)
        opened[k] += max(map(int, got), default=0)
        # three stacks of a phase tell enough
        if crashed[k][0] < 3:
            todo.append(k)
    for k in PHASES:
        print(f"OPENED {SIDE} {os.environ['MODE']} {k}: {crashed[k][0]} crashes in {opened[k]} devices, {crashed[k][1]} runs")
for k, (x, n) in crashed.items():
    print(f"CRASHES {SIDE} {os.environ['MODE']} {k} {x} of {n}")
