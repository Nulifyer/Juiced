"""speed.py <label> <qwen|inkling|...> [code.txt]: tok/s for code, prose, a file edit and a 3-4K prompt, against llama-server on :18400."""
import json, sys, time, urllib.request

URL = "http://localhost:18400/v1/chat/completions"
label, family = sys.argv[1], sys.argv[2]
code = open(sys.argv[3]).read()[:14000]
prompts = {
    "warm": "Say hi.",
    "code": "Write a Python LRU cache class with get, put, delete and resize, type hints and unit tests.",
    "prose": "Write a short essay on why tides differ between coasts.",
    "edit": "Rename the function total to grand_total and return the whole file unchanged otherwise:\n" + "\n".join(f"def step_{i}(x):\n    return total(x) + {i}\n" for i in range(24)),
    "deep": f"{time.time()}{code}\nSummarise.",
}
extra = {"top_p": 0.95, "top_k": 20, "chat_template_kwargs": {"enable_thinking": False}} if family == "qwen" else {"top_p": 1.0, "top_k": 0, "min_p": 0.0, "chat_template_kwargs": {"reasoning_effort": "low"}}
row = {}
for name, text in prompts.items():
    body = {"model": "m", "messages": [{"role": "user", "content": text}], "max_tokens": {"warm": 8, "deep": 16}.get(name, 200), "seed": 7, "temperature": 1.0, **extra}
    request = urllib.request.Request(URL, json.dumps(body).encode(), {"content-type": "application/json"})
    t = json.load(urllib.request.urlopen(request, timeout=600))["timings"]
    if name == "warm":
        continue
    if name == "deep":
        row["prefill"], row["n"] = round(t["prompt_per_second"]), t["prompt_n"]
        continue
    row[name] = round(t["predicted_per_second"], 1)
    if t.get("draft_n"):
        row[name + "_acc"] = round(t["draft_n_accepted"] / t["draft_n"], 2)
print(json.dumps({"label": label, **row}), flush=True)
