#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Sends the tool calls of the three example tasks to a released `ddc`, with no AI model.

    python tools/mcp_tasks.py --ddc path/to/ddc [--work folder]

A task passes when every call is answered without an error, its draft is applied and its files
exist. The three run in order on one project.

The files go to a new temporary folder, or to --work: a folder that does not exist yet, an empty
one, or one an earlier run of this script created, which is replaced.
"""
import argparse, json, os, pathlib, shutil, socket, subprocess, sys, tempfile, time, urllib.request

W, H = 8.0, 6.0
WALL = {"type": "Exterior 380", "height": 2.8}
BOX = [[0, 0], [W, 0], [W, H], [0, H]]
START_WAIT = 120  # seconds
STOP_WAIT = 120
MARKER = ".created-by-mcp-tasks"
MARK = "tools/mcp_tasks.py created this folder and replaces it on its next run\n"


def add(cat, title, items):
    return ("create_elements", {"title": title, "cat": cat, "level": 1, "items": items})


TASKS = [
    {
        "id": "house",
        "ask": "Draw a small house with a door, windows and a roof, and print its drawings.",
        "calls": [
            add("wall", "Walls", [{"a": BOX[i], "b": BOX[(i + 1) % 4], **WALL} for i in range(4)]),
            add("floor", "Ground slab", [{"outer": BOX, "type": "Slab 200"}]),
            add("door", "Door", [{"wall": "wall:n1", "centre": 4.0, "type": "entrance"}]),
            add("window", "Windows", [{"wall": "wall:n1", "centre": 1.6, "type": "triple casement"},
                                      {"wall": "wall:n3", "centre": 4.0, "type": "triple casement"}]),
            add("room", "Room", [{"point": [W / 2, H / 2], "name": "Room", "number": "1"}]),
            add("roof", "Roof", [{"ring": BOX, "slope": 30, "overhang": 0.5, "offset": 2.8}]),
            ("run_checks", {}),
            ("create_drawing_set", {"title": "Drawing set"}),
            ("request_apply", {}),
            ("export_pdf", {"file": "house.pdf"}),
        ],
        "files": ["house.pdf"],
    },
    {
        "id": "quantities",
        "ask": "Tell me what is in the model and put the quantities into a spreadsheet.",
        "calls": [
            ("model_summary", {}),
            ("quantities", {"target": "category=window", "group_by": "type"}),
            ("export_xlsx", {"file": "quantities.xlsx", "kind": "estimate"}),
        ],
        "files": ["quantities.xlsx"],
    },
    {
        "id": "change",
        "ask": "Make every window 100 mm wider and check nothing else broke.",
        "calls": [
            ("query_elements", {"filter": "category:window"}),
            ("run_checks", {}),
            ("update_elements", {"target": {"filter": "category:window"}, "set": {"width": "+0.1 m"}}),
            ("draft_status", {}),
            ("run_checks", {}),
            ("request_apply", {}),
            ("schedule", {"cat": "window"}),
        ],
        "files": [],
    },
]


def created_here(folder):
    try:
        return (folder / MARKER).read_text(encoding="utf-8") == MARK
    except (OSError, ValueError):
        return False


def work_folder(name):
    """An empty folder for the run. Only a folder this script created is ever removed."""
    if name is None:
        return pathlib.Path(tempfile.mkdtemp(prefix="mcp_tasks_")).resolve()
    work = pathlib.Path(name).resolve()
    if work.exists():
        if not work.is_dir():
            sys.exit(f"--work {work} is a file: name a new or empty folder")
        if created_here(work):
            shutil.rmtree(work)
        elif any(work.iterdir()):
            sys.exit(f"--work {work} has files in it that this script did not create; nothing was changed. "
                     "Name a new or empty folder, or leave --work out for a temporary one")
        else:
            return work
    work.mkdir(parents=True)
    (work / MARKER).write_text(MARK, encoding="utf-8", newline="\n")
    return work


class Server:
    def __init__(self, ddc, work, project, out):
        self.token_file = work / "token.txt"
        self.token_file.unlink(missing_ok=True)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            self.port = s.getsockname()[1]
        self.log = open(work / f"{out.stem}.log", "wb")
        self.proc = subprocess.Popen(
            [ddc, "tool", "serve", "--project", str(project), "--out", str(out),
             "--port", str(self.port), "--token-file", str(self.token_file)],
            stdin=subprocess.PIPE, stdout=self.log, stderr=subprocess.STDOUT)
        self.session, self.id = {}, 0
        try:
            self.connect()
        except BaseException:
            self.stop()
            raise

    def connect(self):
        end = time.monotonic() + START_WAIT
        while time.monotonic() < end:
            if self.proc.poll() is not None:
                raise RuntimeError(f"server stopped, see {self.log.name}")
            try:
                socket.create_connection(("127.0.0.1", self.port), 1).close()
                if self.token_file.stat().st_size:
                    break
            except OSError:
                pass
            time.sleep(0.5)
        else:
            raise RuntimeError(f"server did not start in {START_WAIT} s, see {self.log.name}")
        self.token = self.token_file.read_text().strip()
        self.call("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                 "clientInfo": {"name": "mcp-tasks", "version": "1"}})
        self.call("notifications/initialized", notify=True)

    def call(self, method, params=None, notify=False):
        body = {"jsonrpc": "2.0", "method": method, "params": params or {}}
        if not notify:
            self.id += 1
            body["id"] = self.id
        head = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream",
                "Authorization": "Bearer " + self.token, **self.session}
        req = urllib.request.Request(f"http://127.0.0.1:{self.port}/mcp", json.dumps(body).encode(), head)
        with urllib.request.urlopen(req, timeout=300) as r:
            if r.headers.get("Mcp-Session-Id"):
                self.session["Mcp-Session-Id"] = r.headers["Mcp-Session-Id"]
            text = r.read().decode()
        if text.startswith(("event", "data")):
            text = [l[5:] for l in text.splitlines() if l.startswith("data:")][-1]
        return json.loads(text) if text.strip() else {}

    def tool(self, name, args):
        res = self.call("tools/call", {"name": name, "arguments": args})
        result = res.get("result", {})
        if "error" in res or result.get("isError"):
            raise RuntimeError(f"{name}: {json.dumps(res)[:800]}")
        return json.dumps(result)

    def close(self):
        """Lets the server save and end; one that does not end is stopped."""
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=STOP_WAIT)
        finally:
            self.stop()

    def stop(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=30)
        self.log.close()
        self.token_file.unlink(missing_ok=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ddc", required=True)
    ap.add_argument("--work", help="a new or empty folder; without it a temporary one")
    a = ap.parse_args()
    if "DDC_MCP_TOKEN" in os.environ:
        sys.exit("DDC_MCP_TOKEN is set: the server would use it and write no token file. "
                 "Unset it for this script, which makes its own token")
    ddc = str(pathlib.Path(a.ddc).resolve())
    if not os.path.isfile(ddc):
        sys.exit(f"--ddc {ddc}: no such file")
    work = work_folder(a.work)
    print(f"files: {work}", flush=True)
    project = work / "start.ddc"
    subprocess.run([ddc, "new", str(project)], check=True, timeout=300)
    failed = []
    for task in TASKS:
        out = work / f"{task['id']}.ddc"
        server = None
        try:
            server = Server(ddc, work, project, out)
            for name, args in task["calls"]:
                reply = server.tool(name, args)
                print(f"{task['id']}: {name} {reply[:200]}", flush=True)
            if any(name == "request_apply" for name, _ in task["calls"]):
                status = server.tool("draft_status", {})
                if "applied" not in status:
                    raise RuntimeError(f"draft not applied: {status[:600]}")
            server.close()
            server = None
            for name in task["files"]:
                found = [p for p in work.rglob(name) if p.stat().st_size]
                if not found:
                    raise RuntimeError(f"no file {name}")
            if out.exists():
                project = out
            print(f"PASS {task['id']}")
        except Exception as e:  # report every task, then fail
            failed.append(task["id"])
            print(f"FAIL {task['id']}: {e}")
        finally:
            if server:
                server.stop()
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
