# Throw-away: pictures of the AI panel states through --ui-shot.
import os, subprocess
OUT = os.path.abspath("shots"); os.makedirs(OUT, exist_ok=True); os.makedirs("out", exist_ok=True)
EXE = os.path.abspath("target/debug/ddc-app.exe")
STATES = [("plan", None), ("plansteps", None), ("planruns", None), ("after-clean", "after-clean"), ("after-error", "after-error"),
          ("after-remarks", "after-remarks"), ("meter", "meter"), ("details", "details")]
LOOKS = [("en", "light"), ("de", "dark"), ("es", "light"), ("ar", "dark")]
for name, st in [x for x in STATES if x[0] == 'planruns']:
    for lang, theme in LOOKS:
        tag = f"{name}_{lang}_{theme}"
        demo = "steps" if name == "plansteps" else "runs" if name == "planruns" else "build"
        body = f"size 1280x1300\nscale 1\nlang {lang}\ntheme {theme}\nai-mode build\nai-demo {demo}\nai-wait 120\nframes 10\n"
        if st is None:
            body += f"shot {OUT}/{tag}_a.png\n" if name in ("plansteps", "planruns") else ""
            body += "tap 98,691\nframes 10\n" + f"shot {OUT}/{tag}.png\n"
        elif st in ("meter", "details"):
            body += f"ai-state {st}\nframes 10\nshot {OUT}/{tag}.png\n"
        else:
            body += "ai-apply\nframes 10\n"
            if st.startswith("after"):
                body += f"ai-state {st}\nframes 10\n"
            else:
                body += "ai-state after-remarks\nframes 6\n" + f"ai-state {st}\nframes 10\n"
            body += f"shot {OUT}/{tag}.png\n"
        f = f"out/{tag}.txt"; open(f, "w", encoding="utf8").write(body)
        try:
            r = subprocess.run([EXE, "--ui-shot", f, "--no-recovery"], capture_output=True, text=True, timeout=300, encoding="utf8", errors="replace")
            if r.returncode: open(f"out/{tag}.err", "w", encoding="utf8").write(r.stdout[-2000:] + r.stderr[-3000:])
            print(tag, r.returncode, flush=True)
        except subprocess.TimeoutExpired:
            print(tag, "timeout", flush=True)
