# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""speed.py PKG MODEL [shot dir]: work of the main thread (wasm) per operation on a big model; one JSON line"""
import sys,json,time,threading,statistics as st,functools
from http.server import SimpleHTTPRequestHandler,ThreadingHTTPServer
from pathlib import Path
from playwright.sync_api import sync_playwright
pkg,model=Path(sys.argv[1]).resolve(),Path(sys.argv[2]).resolve(); shots=Path(sys.argv[3]) if len(sys.argv)>3 else None
PAGE=b"""<!doctype html><meta charset=utf-8><style>html,body{margin:0;height:100%;overflow:hidden}canvas{display:block;width:100%;height:100%}</style><canvas id=ddc></canvas><script type=module>
const F=window.F=[],raf=window.requestAnimationFrame.bind(window);
window.requestAnimationFrame=(f)=>raf((t)=>{const a=performance.now();f(t);F.push([a,performance.now()-a])});
window.idle=async()=>{for(let q=performance.now();;){await new Promise(r=>setTimeout(r,100));const l=[...F].reverse().find(x=>x[1]>4);if(performance.now()-Math.max(q,l?l[0]+l[1]:0)>1200)return}};
window.work=async(fn)=>{await idle();const a=performance.now();const r=await fn();const s=performance.now()-a;await idle();return{r,ms:s+F.filter(x=>x[0]>=a).reduce((n,x)=>n+x[1],0)}};
import init,{WebEditor} from "/pkg/ddc_web_editor.js";
await init();const ed=new WebEditor();await ed.start("ddc",false,false);ed.set_view_only(false);ed.set_locale("en");window.X={ed};
</script>"""
class H(SimpleHTTPRequestHandler):
    extensions_map={**SimpleHTTPRequestHandler.extensions_map,".wasm":"application/wasm",".js":"text/javascript"}
    def translate_path(s,p):
        p=p.split("?")[0]; return str(model) if p=="/m.ddc" else str(pkg/p[5:])
    def do_GET(s):
        if s.path=="/": s.send_response(200);s.send_header("Content-Type","text/html");s.end_headers();s.wfile.write(PAGE)
        else: super().do_GET()
    def log_message(s,*a): pass
srv=ThreadingHTTPServer(("127.0.0.1",0),H); threading.Thread(target=srv.serve_forever,daemon=True).start(); o={}
with sync_playwright() as p:
    b=p.chromium.launch(headless=True,args=["--use-angle=swiftshader","--enable-unsafe-swiftshader","--ignore-gpu-blocklist"]); g=b.new_page(viewport={"width":1400,"height":900}); g.set_default_timeout(400000)
    errs=[]; g.on("console",lambda m: m.type=="error" and errs.append(m.text[:300])); g.on("pageerror",lambda e:errs.append(str(e)[:200])); g.goto(f"http://127.0.0.1:{srv.server_address[1]}/"); g.wait_for_function("window.X&&X.ed.first_frame_ms()>0")
    shot=lambda n: shots and (shots.mkdir(parents=True,exist_ok=True),g.screenshot(path=str(shots/f"{n}.png")))
    def palette(t):
        g.keyboard.press("Escape"); g.keyboard.press("Escape"); g.evaluate("idle()"); g.mouse.move(700,500); g.keyboard.press("Control+k"); time.sleep(1); g.keyboard.type(t); time.sleep(1.5); shot("pal_"+t.replace(" ","_"))
        g.evaluate("window.K=performance.now()"); g.keyboard.press("Enter"); time.sleep(.3); g.evaluate("idle()")
        return g.evaluate("F.filter(x=>x[0]>=K).reduce((n,x)=>n+x[1],0)")
    g.evaluate("(async()=>{window.B=new Uint8Array(await(await fetch('/m.ddc')).arrayBuffer())})()")
    o["open"]=g.evaluate("work(()=>{X.ed.load_model(B);return 0})")["ms"]; o["counts"]=json.loads(g.evaluate("X.ed.counts()")); shot("plan")
    def edits():
        v=[]; i=0
        while len(v)<6 and i<60:
            r=g.evaluate("(i)=>work(()=>{X.ed.select_wall(i);return X.ed.move_selection(0.02,0.02)})",i); i+=1
            if r["r"]=="": v.append(r["ms"])
        return st.median(v) if v else None
    o["edit_plan"]=edits()
    o["section"]=palette("Section here"); shot("section")
    o["open_3d"]=palette("3D view"); shot("3d"); o["edit_3d"]=edits()
    def orbit():
        g.keyboard.press("Escape"); g.keyboard.press("Escape"); g.evaluate("idle()"); g.mouse.move(500,700); g.mouse.down(); g.evaluate("window.K=performance.now()")
        for k in range(60): g.mouse.move(500+k*5,700-k); g.evaluate("new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)))")
        v=g.evaluate("F.filter(x=>x[0]>=K&&x[1]>1).map(x=>x[1])"); g.mouse.up(); return len(v),st.median(v) if v else None
    o["orbit_frames"],o["orbit_frame"]=orbit(); shot("orbit")
    o["errs"]=errs[:3]; b.close()
print(json.dumps({k:round(v,1) if isinstance(v,float) else v for k,v in o.items()}),flush=True)
