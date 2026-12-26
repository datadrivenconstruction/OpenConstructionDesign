# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# PROBE, not for merge: the ddc-model tests again and again; a test over its limit gets the stacks printed
import collections, os, re, signal, subprocess, sys, threading, time

CMD = ["cargo", "test", "--locked", "-p", "ddc-model", "--features", "test-hooks", "--no-fail-fast"]
RUNS, PER_TEST, PER_RUN, BUDGET = 20, 840, 2400, 325 * 60
SLOW = re.compile(r"test (\S+) has been running for over")
DONE = re.compile(r"test (\S+)(?: - should panic)? \.\.\. ")


def stacks():
    for pid in subprocess.run(["pgrep", "-f", "target/debug/(deps|build)/"], capture_output=True, text=True).stdout.split():
        print(f"--- stacks of {pid}", flush=True)
        subprocess.run(["sudo", "gdb", "-p", pid, "-batch", "-ex", "set pagination off", "-ex", "thread apply all bt 40"])
        sys.stdout.flush()


began, bad, done_runs = time.time(), 0, 0
for i in range(1, RUNS + 1):
    if time.time() - began > BUDGET - 17 * 60:
        break
    t0, slow, tail, state = time.time(), {}, collections.deque(maxlen=40), {"last": "-", "ok": 0, "failed": 0}
    p = subprocess.Popen(CMD, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)

    def read():
        for line in p.stdout:
            line = line.rstrip()
            tail.append(line)
            if m := SLOW.search(line):
                slow[m[1]] = time.time()
            elif m := DONE.search(line):
                slow.pop(m[1], None)
                state["last"] = m[1]
            if m := re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", line):
                state["ok"] += int(m[1])
                state["failed"] += int(m[2])
                slow.clear()
            if re.search(r"FAILED|panicked at|^error", line):
                print(line, flush=True)

    th = threading.Thread(target=read, daemon=True)
    th.start()
    while p.poll() is None:
        time.sleep(10)
        over = [n for n, t in list(slow.items()) if time.time() - t > PER_TEST - 60]
        if over or time.time() - t0 > PER_RUN:
            print(f"run {i}: TIME LIMIT; over the test limit: {over}; running over 60 s: {sorted(slow)}; last finished: {state['last']}")
            print("\n".join(tail), flush=True)
            stacks()
            os.killpg(p.pid, signal.SIGKILL)
            sys.exit(1)
    th.join(60)
    done_runs, bad = i, bad + (p.returncode != 0)
    print(f"run {i}: rc {p.returncode}, passed {state['ok']}, failed {state['failed']}, {time.time() - t0:.0f} s", flush=True)

print(f"runs done {done_runs} of {RUNS}, red {bad}")
sys.exit(1 if bad else 0)
