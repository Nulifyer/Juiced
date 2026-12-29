"""depth.py <label> <text file> [targets]: prompt-reading and writing tok/s as one conversation grows, against llama-server on :18400."""
import json, sys, time, urllib.request

BASE = "http://localhost:18400"
label, text = sys.argv[1], open(sys.argv[2]).read()
targets = [int(t) for t in (sys.argv[3] if len(sys.argv) > 3 else "4096,16384,32768").split(",")]


def post(path, body):
    request = urllib.request.Request(BASE + path, json.dumps(body).encode(), {"content-type": "application/json"})
    return json.load(urllib.request.urlopen(request, timeout=1200))


tokens = post("/tokenize", {"content": f"{time.time()}\n{text}"})["tokens"]
assert len(tokens) >= targets[-1], len(tokens)
post("/completion", {"prompt": tokens[-40:], "n_predict": 4})
row = {}
for n in targets:
    t = post("/completion", {"prompt": tokens[:n], "n_predict": 96, "ignore_eos": True, "seed": 7, "temperature": 1.0, "top_k": 0, "top_p": 1.0, "min_p": 0.0, "cache_prompt": True})["timings"]
    row[n] = {"read": round(t["prompt_per_second"]), "read_n": t["prompt_n"], "write": round(t["predicted_per_second"], 1)}
    if t.get("draft_n"):
        row[n]["acc"] = round(t["draft_n_accepted"] / t["draft_n"], 2)
print(json.dumps({"label": label, **row}), flush=True)
