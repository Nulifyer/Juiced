#!/usr/bin/env python3
"""Sweep llama.cpp launch configs for one Juiced model with the speed suite."""
import json, sys, time, urllib.request, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import eval as E

M = sys.argv[1]
OUT = sys.argv[2]
CONFIGS = json.loads(open(sys.argv[3]).read())
J = E.BASE

def req(method, path, body=None):
    r = urllib.request.Request(J + path, method=method, data=json.dumps(body).encode() if body else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=1200) as f:
        return json.load(f)

def unload():
    try:
        req("POST", "/unload", {"model_name": M})
    except Exception as e:
        print("unload", e)

results = json.load(open(OUT)) if os.path.exists(OUT) else {}
sampling = {"temperature": 1.0, "top_p": 0.95, "top_k": 20, "min_p": 0.0}
for name, cfg in CONFIGS.items():
    if name in results:
        continue
    unload()
    if "package" in cfg:
        rt = req("GET", f"/models/{M}/runtime")
        if rt["current"] != cfg["package"]:
            req("POST", f"/models/{M}/runtime", {"expected_revision": rt["revision"], "change": {"action": "promote", "package": cfg["package"]}})
    rev = req("GET", f"/models/{M}/options")["revision"]
    req("POST", f"/models/{M}/options", {"expected_revision": rev, "options": cfg["options"], "extra_args": cfg["extra_args"]})
    t0 = time.time()
    warm = E.chat(M, [E.U("Say hi.")], None, 64, sampling)
    load_s = time.time() - t0
    log = lambda s: print(f"[{name}] {s}", flush=True)
    log(f"load+first reply {load_s:.1f}s {warm.get('error','')}")
    rows = E.run_speed(M, sampling, log)
    results[name] = {"cfg": cfg, "load_s": load_s, "rows": rows}
    json.dump(results, open(OUT, "w"), indent=1)
print("done")
