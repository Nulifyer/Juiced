#!/usr/bin/env python3
"""Agent-model eval against an OpenAI-compatible endpoint (Juiced).

Suites: tools (BFCL-style AST checks), agent (multi-step tasks with real tests),
needle (retrieval at several prompt sizes), speed (prefill/decode/MTP).
"""
import argparse
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request

from hard_tasks import HARD

BASE = os.environ.get("JUICED", "https://juiced.swarm.nulteck.com/v1")


def chat(model, messages, tools=None, max_tokens=4096, sampling=None, timeout=3600, extra=None):
    body = {"model": model, "messages": messages, "max_tokens": max_tokens}
    body.update(sampling or {})
    if tools:
        body["tools"] = tools
    if extra:
        body.update(extra)
    req = urllib.request.Request(
        BASE + "/chat/completions",
        data=json.dumps(body).encode(),
        headers={"content-type": "application/json"},
    )
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            out = json.load(r)
    except urllib.error.HTTPError as e:
        return {"error": f"HTTP {e.code}: {e.read()[:500].decode(errors='replace')}", "wall": time.time() - t0}
    except Exception as e:  # noqa: BLE001
        return {"error": repr(e), "wall": time.time() - t0}
    out["wall"] = time.time() - t0
    return out


def tokenize(model, text):
    req = urllib.request.Request(
        BASE + "/tokenize",
        data=json.dumps({"model": model, "content": text}).encode(),
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(req, timeout=600) as r:
        return len(json.load(r)["tokens"])


def fn(name, desc, props, required):
    return {"type": "function", "function": {"name": name, "description": desc,
            "parameters": {"type": "object", "properties": props, "required": required}}}


S = {"type": "string"}
N = {"type": "number"}
I = {"type": "integer"}
TOOLS = {
    "get_weather": fn("get_weather", "Current weather for a city.", {"city": S, "unit": {"type": "string", "enum": ["celsius", "fahrenheit"]}}, ["city"]),
    "search_flights": fn("search_flights", "Search one-way flights.", {"origin": {"type": "string", "description": "IATA code"}, "destination": {"type": "string", "description": "IATA code"}, "date": {"type": "string", "description": "YYYY-MM-DD"}, "passengers": I, "cabin": {"type": "string", "enum": ["economy", "premium", "business", "first"]}}, ["origin", "destination", "date"]),
    "convert_currency": fn("convert_currency", "Convert money between currencies.", {"amount": N, "from_currency": {"type": "string", "description": "ISO 4217 code"}, "to_currency": {"type": "string", "description": "ISO 4217 code"}}, ["amount", "from_currency", "to_currency"]),
    "send_email": fn("send_email", "Send an email.", {"to": {"type": "array", "items": S}, "subject": S, "body": S, "cc": {"type": "array", "items": S}}, ["to", "subject", "body"]),
    "create_calendar_event": fn("create_calendar_event", "Create a calendar event.", {"title": S, "start": {"type": "string", "description": "ISO 8601 local datetime, e.g. 2027-01-10T14:00"}, "duration_minutes": I, "attendees": {"type": "array", "items": S}}, ["title", "start", "duration_minutes"]),
    "get_stock_price": fn("get_stock_price", "Latest price for a stock ticker.", {"ticker": S}, ["ticker"]),
    "calculate_mortgage": fn("calculate_mortgage", "Monthly mortgage payment.", {"principal": N, "annual_rate_percent": N, "years": I}, ["principal", "annual_rate_percent", "years"]),
    "search_files": fn("search_files", "Find files by glob pattern.", {"pattern": S, "directory": S, "recursive": {"type": "boolean"}}, ["pattern"]),
    "run_sql": fn("run_sql", "Run a read-only SQL query on the analytics database.", {"query": S}, ["query"]),
    "set_thermostat": fn("set_thermostat", "Set a room's thermostat.", {"room": S, "temperature": N, "mode": {"type": "string", "enum": ["heat", "cool", "auto"]}}, ["room", "temperature", "mode"]),
    "translate_text": fn("translate_text", "Translate text.", {"text": S, "target_language": {"type": "string", "description": "ISO 639-1 code"}}, ["text", "target_language"]),
    "get_user": fn("get_user", "Fetch a user record by id.", {"user_id": I}, ["user_id"]),
    "update_user": fn("update_user", "Update fields of a user.", {"user_id": I, "fields": {"type": "object", "properties": {"email": S, "name": S, "role": {"type": "string", "enum": ["viewer", "editor", "admin"]}}}}, ["user_id", "fields"]),
    "create_github_issue": fn("create_github_issue", "Open a GitHub issue.", {"repo": {"type": "string", "description": "owner/name"}, "title": S, "body": S, "labels": {"type": "array", "items": S}}, ["repo", "title"]),
    "kubectl_scale": fn("kubectl_scale", "Scale a Kubernetes deployment.", {"deployment": S, "replicas": I, "namespace": S}, ["deployment", "replicas"]),
}
ALL = list(TOOLS)


def tools_for(*names, distractors=4, seed=0):
    rng = random.Random(seed)
    pool = [n for n in ALL if n not in names]
    pick = list(names) + rng.sample(pool, distractors)
    rng.shuffle(pick)
    return [TOOLS[n] for n in pick]


# Matchers: literal (case-insensitive for strings), ("re", pattern), ("num", value), ("any",), ("set", [...]), ("in", [...])
def match(spec, val):
    if isinstance(spec, tuple):
        kind = spec[0]
        if kind == "re":
            return isinstance(val, str) and re.search(spec[1], val, re.I | re.S) is not None
        if kind == "num":
            try:
                return abs(float(val) - spec[1]) <= (spec[2] if len(spec) > 2 else 1e-6)
            except (TypeError, ValueError):
                return False
        if kind == "any":
            return True
        if kind == "in":
            return any(match(s, val) for s in spec[1])
        if kind == "set":
            return isinstance(val, list) and sorted(str(v).lower() for v in val) == sorted(str(v).lower() for v in spec[1])
        if kind == "obj":
            return isinstance(val, dict) and all(k in val and match(v, val[k]) for k, v in spec[1].items()) and set(val) <= set(spec[1]) | set(spec[2] if len(spec) > 2 else [])
    if isinstance(spec, str):
        return isinstance(val, str) and val.strip().lower() == spec.lower()
    if isinstance(spec, bool):
        return val is spec or str(val).lower() == str(spec).lower()
    if isinstance(spec, (int, float)):
        return match(("num", spec), val)
    return spec == val


def call_ok(exp, call):
    if call["name"] != exp["name"]:
        return False
    args = call["args"]
    props = TOOLS[exp["name"]]["function"]["parameters"]["properties"]
    for k, v in exp["args"].items():
        if k not in args or not match(v, args[k]):
            return False
    allowed_extra = set(exp.get("optional_ok", props.keys()))
    return all(k in exp["args"] or k in allowed_extra for k in args)


def calls_ok(expected, calls, ordered=False):
    if expected is None:
        return not calls
    if len(calls) != len(expected):
        return False
    if ordered:
        return all(call_ok(e, c) for e, c in zip(expected, calls))
    remaining = list(calls)
    for e in expected:
        hit = next((c for c in remaining if call_ok(e, c)), None)
        if hit is None:
            return False
        remaining.remove(hit)
    return True


SYS = "You are a helpful assistant with tools. Today is Sunday 2026-12-06. Call tools only when they are needed; ask for missing required details instead of guessing."


def tc(name, args):
    return {"name": name, "args": args}


def prior(call_name, args, result, call_id="call_1"):
    return [
        {"role": "assistant", "content": "", "tool_calls": [{"id": call_id, "type": "function", "function": {"name": call_name, "arguments": json.dumps(args)}}]},
        {"role": "tool", "tool_call_id": call_id, "content": json.dumps(result)},
    ]


def U(t):
    return {"role": "user", "content": t}


CASES = [
    # simple
    ("simple", [U("What's the weather in Tokyo right now? Fahrenheit please.")], ["get_weather"], [tc("get_weather", {"city": ("re", "tokyo"), "unit": "fahrenheit"})]),
    ("simple", [U("Convert 250 euros to Japanese yen.")], ["convert_currency"], [tc("convert_currency", {"amount": 250, "from_currency": "EUR", "to_currency": "JPY"})]),
    ("simple", [U("Scale the api-gateway deployment in the prod namespace to 6 replicas.")], ["kubectl_scale"], [tc("kubectl_scale", {"deployment": "api-gateway", "replicas": 6, "namespace": "prod"})]),
    ("simple", [U("How is NVIDIA's stock doing? Get me the current price.")], ["get_stock_price"], [tc("get_stock_price", {"ticker": "NVDA"})]),
    ("simple", [U("What's the monthly payment on a $420,000 mortgage at 6.25% over 30 years?")], ["calculate_mortgage"], [tc("calculate_mortgage", {"principal": 420000, "annual_rate_percent": 6.25, "years": 30})]),
    ("simple", [U("Translate 'where is the train station?' into German.")], ["translate_text"], [tc("translate_text", {"text": ("re", "train station"), "target_language": ("in", ["de", "german"])})]),
    ("simple", [U("Set the bedroom thermostat to 19.5 degrees on heat.")], ["set_thermostat"], [tc("set_thermostat", {"room": ("re", "bedroom"), "temperature": 19.5, "mode": "heat"})]),
    ("simple", [U("Find every Python file under the src directory, including subfolders.")], ["search_files"], [tc("search_files", {"pattern": ("re", r"\*\.py$"), "directory": ("re", r"^\.?/?src/?$"), "recursive": True})]),
    # parallel
    ("parallel", [U("Weather in Paris, London and Rome, in celsius.")], ["get_weather"], [tc("get_weather", {"city": ("re", c), "unit": "celsius"}) for c in ["paris", "london", "rome"]]),
    ("parallel", [U("Get me the current prices of Apple and Microsoft stock.")], ["get_stock_price"], [tc("get_stock_price", {"ticker": "AAPL"}), tc("get_stock_price", {"ticker": "MSFT"})]),
    ("parallel", [U("Convert 100 US dollars to euros, and also 100 US dollars to British pounds.")], ["convert_currency"], [tc("convert_currency", {"amount": 100, "from_currency": "USD", "to_currency": t}) for t in ["EUR", "GBP"]]),
    ("parallel", [U("Pull up the records for users 17 and 42.")], ["get_user"], [tc("get_user", {"user_id": 17}), tc("get_user", {"user_id": 42})]),
    ("parallel", [U("What's the weather in Oslo, and what's Tesla trading at?")], ["get_weather", "get_stock_price"], [tc("get_weather", {"city": ("re", "oslo")}), tc("get_stock_price", {"ticker": "TSLA"})]),
    ("parallel", [U("Search flights SFO to JFK on 2027-01-15 and JFK back to SFO on 2027-01-22, for 2 passengers each way.")], ["search_flights"], [tc("search_flights", {"origin": "SFO", "destination": "JFK", "date": "2027-01-15", "passengers": 2}), tc("search_flights", {"origin": "JFK", "destination": "SFO", "date": "2027-01-22", "passengers": 2})]),
    # complex arguments
    ("complex", [U("Email ana@example.com and raj@example.com with subject 'Q4 plan' saying the draft is ready for review. CC lead@example.com.")], ["send_email"], [tc("send_email", {"to": ("set", ["ana@example.com", "raj@example.com"]), "subject": ("re", "q4 plan"), "body": ("re", "draft"), "cc": ("set", ["lead@example.com"])})]),
    ("complex", [U("Put a 90 minute 'Design review' on my calendar for January 10th 2027 at 2pm with alice@example.com and bob@example.com.")], ["create_calendar_event"], [tc("create_calendar_event", {"title": ("re", "design review"), "start": ("re", r"^2027-01-10T14:00"), "duration_minutes": 90, "attendees": ("set", ["alice@example.com", "bob@example.com"])})]),
    ("complex", [U("Make user 42 an admin and change their email to ops@example.com.")], ["update_user", "get_user"], [tc("update_user", {"user_id": 42, "fields": ("obj", {"role": "admin", "email": "ops@example.com"})})]),
    ("complex", [U("Open an issue in nulifyer/juiced titled 'Qwen4 MTP draft acceptance is low' with labels bug and p1.")], ["create_github_issue"], [tc("create_github_issue", {"repo": "nulifyer/juiced", "title": ("re", "mtp"), "labels": ("set", ["bug", "p1"])})]),
    ("complex", [U("How many orders were placed in 2026? The table is orders and the timestamp column is created_at.")], ["run_sql"], [tc("run_sql", {"query": ("re", r"select\s+count\(.*from\s+orders.*2026")})]),
    ("complex", [U("Find business class flights from Boston to Chicago O'Hare next Friday for one person.")], ["search_flights"], [tc("search_flights", {"origin": "BOS", "destination": "ORD", "date": "2026-12-11", "cabin": "business", "passengers": ("in", [1])})]),
    # irrelevance / clarification
    ("irrelevance", [U("What's the capital of Australia?")], ["get_weather"], None),
    ("irrelevance", [U("Write a haiku about autumn leaves.")], ["translate_text"], None),
    ("irrelevance", [U("What is 17 times 23?")], ["calculate_mortgage"], None),
    ("irrelevance", [U("What's the weather like?")], ["get_weather"], None),
    ("irrelevance", [U("Delete user 42 permanently.")], ["get_user", "update_user"], None),
    ("irrelevance", [U("Explain in two sentences what kubectl scale does.")], ["kubectl_scale"], None),
    # multi-turn
    ("multi_turn", [U("Weather in Paris?")] + prior("get_weather", {"city": "Paris"}, {"temp_c": 18, "conditions": "sunny"}) + [{"role": "assistant", "content": "It's 18°C and sunny in Paris."}, U("Nice. Check Berlin too.")], ["get_weather"], [tc("get_weather", {"city": ("re", "berlin")})]),
    ("multi_turn", [U("Who is user 42?")] + prior("get_user", {"user_id": 42}, {"id": 42, "name": "Dana Ruiz", "email": "dana.ruiz@example.org"}) + [{"role": "assistant", "content": "User 42 is Dana Ruiz (dana.ruiz@example.org)."}, U("Email her that her account review is complete. Subject: Account review.")], ["send_email", "get_user"], [tc("send_email", {"to": ("set", ["dana.ruiz@example.org"]), "subject": ("re", "account review"), "body": ("re", "review")})]),
    ("multi_turn", [U("What's the weather in Pariss, France?")] + prior("get_weather", {"city": "Pariss"}, {"error": "city not found: Pariss"}), ["get_weather"], [tc("get_weather", {"city": ("re", "^paris")})]),
    ("multi_turn", [U("Find me a flight from SEA to LAX on 2027-02-03.")] + prior("search_flights", {"origin": "SEA", "destination": "LAX", "date": "2027-02-03"}, {"flights": [{"flight": "AS 1342", "depart": "07:10", "price_usd": 389}, {"flight": "DL 2210", "depart": "11:45", "price_usd": 312}, {"flight": "UA 501", "depart": "18:20", "price_usd": 451}]}) + [U("Which one is cheapest?")], ["search_flights"], None, ("re", r"312|DL ?2210")),
    ("multi_turn", [U("Get user 7's email address and then send them a 'Welcome aboard' email with subject 'Welcome'.")], ["get_user", "send_email"], [tc("get_user", {"user_id": 7})]),
    ("multi_turn", [U("Convert 1,000 USD to EUR.")] + prior("convert_currency", {"amount": 1000, "from_currency": "USD", "to_currency": "EUR"}, {"amount": 921.4, "currency": "EUR"}) + [{"role": "assistant", "content": "1,000 USD is 921.40 EUR."}, U("Now convert that euro amount to yen.")], ["convert_currency"], [tc("convert_currency", {"amount": ("num", 921.4, 0.01), "from_currency": "EUR", "to_currency": "JPY"})]),
]


def parse_calls(msg):
    out = []
    for c in msg.get("tool_calls") or []:
        try:
            args = json.loads(c["function"].get("arguments") or "{}")
        except json.JSONDecodeError:
            args = {"__unparsed__": c["function"].get("arguments")}
        out.append({"name": c["function"]["name"], "args": args})
    return out


def run_tools(model, sampling, max_tokens, repeats, log):
    rows = []
    for rep in range(repeats):
        for i, case in enumerate(CASES):
            cat, msgs, names, expected = case[:4]
            text_check = case[4] if len(case) > 4 else None
            res = chat(model, [{"role": "system", "content": SYS}] + msgs, tools_for(*names, seed=i), max_tokens, sampling)
            if "error" in res:
                ok, calls, content = False, [], res["error"]
            else:
                m = res["choices"][0]["message"]
                calls = parse_calls(m)
                content = m.get("content") or ""
                ok = calls_ok(expected, calls)
                if ok and text_check:
                    ok = match(text_check, content)
            row = {"rep": rep, "case": i, "cat": cat, "ok": ok, "calls": calls, "content": content[:300],
                   "reasoning_chars": len((res.get("choices") or [{}])[0].get("message", {}).get("reasoning_content") or "") if "choices" in res else 0,
                   "usage": res.get("usage"), "timings": res.get("timings"), "wall": res.get("wall"), "finish": (res.get("choices") or [{}])[0].get("finish_reason") if "choices" in res else None}
            rows.append(row)
            log(f"tools rep{rep} #{i:02d} {cat:11s} {'PASS' if ok else 'FAIL'} {res.get('wall', 0):6.1f}s calls={json.dumps(calls)[:160]}")
    by = {}
    for r in rows:
        by.setdefault(r["cat"], []).append(r["ok"])
    summary = {k: f"{sum(v)}/{len(v)}" for k, v in by.items()}
    summary["total"] = f"{sum(r['ok'] for r in rows)}/{len(rows)}"
    return {"summary": summary, "rows": rows}


# ---------------- agent tasks ----------------
AGENT_TOOLS = [
    fn("list_files", "List files in the workspace (recursive).", {}, []),
    fn("read_file", "Read a text file from the workspace.", {"path": S}, ["path"]),
    fn("write_file", "Create or overwrite a text file in the workspace.", {"path": S, "content": S}, ["path", "content"]),
    fn("run_tests", "Run the workspace test suite (python test_*.py files) and return the output.", {}, []),
    fn("finish", "Call when the task is complete, with a short summary or the requested answer.", {"answer": S}, ["answer"]),
]

TASKS = {
    "fix_median": {
        "prompt": "The tests in this workspace fail. Find and fix the bug in the library code (do not edit the tests). Call finish when the tests pass.",
        "files": {
            "stats.py": "def mean(xs):\n    return sum(xs) / len(xs)\n\n\ndef median(xs):\n    s = sorted(xs)\n    n = len(s)\n    return s[n // 2]\n\n\ndef mode(xs):\n    counts = {}\n    for x in xs:\n        counts[x] = counts.get(x, 0) + 1\n    return max(counts, key=counts.get)\n",
            "test_stats.py": "from stats import mean, median, mode\nassert mean([1, 2, 3]) == 2\nassert median([3, 1, 2]) == 2\nassert median([4, 1, 3, 2]) == 2.5\nassert median([7]) == 7\nassert mode([1, 2, 2, 3]) == 2\nprint('ok')\n",
        },
        "hidden": "from stats import median\nassert median([10, 2, 8, 4]) == 6\nassert median([1, 1, 2, 2, 3, 9]) == 2\nassert median([5, 3]) == 4\n",
    },
    "slugify": {
        "prompt": "Implement slugify() in text.py so it meets its docstring. Make the tests pass, then call finish.",
        "files": {
            "text.py": "def slugify(title: str, max_len: int = 40) -> str:\n    \"\"\"Return a URL slug.\n\n    - lowercase ASCII; accented Latin letters lose their accents (é -> e)\n    - runs of anything that is not a-z or 0-9 become a single '-'\n    - no leading or trailing '-'\n    - at most max_len characters, cut at a '-' boundary when possible (never mid-word\n      unless the first word alone is longer than max_len), with no trailing '-'\n    \"\"\"\n    raise NotImplementedError\n",
            "test_text.py": "from text import slugify\nassert slugify('Hello, World!') == 'hello-world'\nassert slugify('  Crème Brûlée  recipe ') == 'creme-brulee-recipe'\nassert slugify('a--b__c') == 'a-b-c'\nassert slugify('The quick brown fox jumps over', max_len=15) == 'the-quick-brown'\nprint('ok')\n",
        },
        "hidden": "from text import slugify\nassert slugify('Ünïcödé Tëst 2026') == 'unicode-test-2026'\nassert slugify('one two three', max_len=9) == 'one-two'\nassert slugify('supercalifragilistic', max_len=5) == 'super'\nassert slugify('---') == ''\nassert slugify('Rock & Roll') == 'rock-roll'\n",
    },
    "config_parser": {
        "prompt": "app.py loads settings with config.parse_kv(), but quoted values and comments are mishandled, so the tests fail. Fix config.py (not the tests) and call finish when the tests pass.",
        "files": {
            "config.py": "def parse_kv(text):\n    out = {}\n    for line in text.splitlines():\n        if not line.strip():\n            continue\n        key, value = line.split('=')\n        out[key.strip()] = value.strip()\n    return out\n",
            "app.py": "from config import parse_kv\n\n\ndef load(path):\n    with open(path) as f:\n        return parse_kv(f.read())\n",
            "test_config.py": "from config import parse_kv\ntext = '''\n# database settings\nhost = db.local\nport=5432  # default port\nname = \"orders # main\"\nurl = postgres://u:p@h/db?a=b\n\n'''\nc = parse_kv(text)\nassert c == {'host': 'db.local', 'port': '5432', 'name': 'orders # main', 'url': 'postgres://u:p@h/db?a=b'}, c\nprint('ok')\n",
        },
        "hidden": "from config import parse_kv\nc = parse_kv(\"a = 'x = y'\\n  # c\\nb=\\\"q\\\" # t\\nc = plain#notcomment\")\nassert c['a'] == 'x = y', c\nassert c['b'] == 'q', c\n",
    },
    "log_investigation": {
        "prompt": "The logs/ folder holds request logs from three hosts. Which request id had the highest latency, on which host, and what was that latency? Answer with finish.",
        "files": {},
        "gen": "logs",
    },
    "report_json": {
        "prompt": "Add a 'json' format to report.render() alongside 'text'. JSON output must be an object with keys 'total' (sum of amounts) and 'items' (the rows sorted by amount descending, each {\"name\", \"amount\"}). Unknown formats must raise ValueError. Add tests for it in test_report.py, make all tests pass, then call finish.",
        "files": {
            "report.py": "def render(rows, fmt='text'):\n    total = sum(r['amount'] for r in rows)\n    lines = [f\"{r['name']}: {r['amount']:.2f}\" for r in rows]\n    lines.append(f'TOTAL: {total:.2f}')\n    return '\\n'.join(lines)\n",
            "test_report.py": "from report import render\nrows = [{'name': 'a', 'amount': 1.5}, {'name': 'b', 'amount': 2}]\nassert render(rows) == 'a: 1.50\\nb: 2.00\\nTOTAL: 3.50'\nprint('ok')\n",
        },
        "hidden": "import json\nfrom report import render\nrows = [{'name': 'a', 'amount': 1.5}, {'name': 'b', 'amount': 2}, {'name': 'c', 'amount': 0.25}]\nd = json.loads(render(rows, 'json'))\nassert abs(d['total'] - 3.75) < 1e-9, d\nassert [i['name'] for i in d['items']] == ['b', 'a', 'c'], d\nassert render(rows) .endswith('TOTAL: 3.75')\ntry:\n    render(rows, 'xml')\n    raise SystemExit('no ValueError')\nexcept ValueError:\n    pass\n",
    },
}


TASKS.update(HARD)


def gen_logs(ws):
    rng = random.Random(7)
    os.makedirs(os.path.join(ws, "logs"))
    best = None
    for host in ["web-01", "web-02", "web-03"]:
        lines = []
        for k in range(400):
            rid = f"req-{rng.randrange(16**6):06x}"
            lat = rng.randint(5, 1900)
            lines.append(f"2026-12-05T{rng.randrange(24):02d}:{rng.randrange(60):02d}:{rng.randrange(60):02d}Z host={host} id={rid} path=/api/{rng.choice(['users','orders','search','cart'])} status={rng.choice([200,200,200,201,404,500])} latency_ms={lat}")
            if best is None or lat > best[2]:
                best = (rid, host, lat)
        if host == "web-02":
            lines.insert(237, f"2026-12-05T13:37:00Z host=web-02 id=req-c0ffee path=/api/search status=200 latency_ms=4821")
            best = ("req-c0ffee", "web-02", 4821)
        with open(os.path.join(ws, "logs", f"{host}.log"), "w") as f:
            f.write("\n".join(lines) + "\n")
    return best


def run_py_tests(ws, extra=None):
    files = sorted(f for f in os.listdir(ws) if f.startswith("test_") and f.endswith(".py"))
    out = []
    ok = True
    if extra:
        with open(os.path.join(ws, "_hidden_check.py"), "w") as f:
            f.write(extra)
        files = ["_hidden_check.py"]
    for f in files:
        try:
            p = subprocess.run([sys.executable, "-s", "-E", f], cwd=ws, capture_output=True, text=True, timeout=30, env={"PATH": "/usr/bin:/bin"})
            out.append(f"$ python {f}\n{p.stdout[-1500:]}{p.stderr[-1500:]}exit={p.returncode}")
            ok &= p.returncode == 0
        except subprocess.TimeoutExpired:
            out.append(f"$ python {f}\nTIMEOUT")
            ok = False
    return ok, "\n".join(out) or "no test files"


def safe(ws, path):
    full = os.path.realpath(os.path.join(ws, path))
    if not full.startswith(os.path.realpath(ws) + os.sep):
        raise ValueError("path outside workspace")
    return full


def run_agent(model, sampling, max_tokens, max_turns, root, log, only=None, preamble=''):
    results = {}
    for name, task in TASKS.items():
        if only and name not in only:
            continue
        ws = tempfile.mkdtemp(prefix=f"{name}-", dir=root)
        for p, c in task["files"].items():
            with open(os.path.join(ws, p), "w") as f:
                f.write(c)
        answer_key = gen_logs(ws) if task.get("gen") == "logs" else None
        msgs = [{"role": "system", "content": preamble + "You are a coding agent working in a sandboxed workspace. Use the tools to inspect and change files. Work step by step and verify your work."}, U(task["prompt"])]
        t0 = time.time()
        turns = tool_calls = comp_tokens = 0
        read_ms = write_ms = read_n = 0
        final = None
        err = None
        for turn in range(max_turns):
            turns += 1
            res = chat(model, msgs, AGENT_TOOLS, max_tokens, sampling)
            if "error" in res:
                err = res["error"]
                break
            comp_tokens += res["usage"]["completion_tokens"]
            tm = res.get("timings") or {}
            read_ms += tm.get("prompt_ms") or 0
            write_ms += tm.get("predicted_ms") or 0
            read_n += tm.get("prompt_n") or 0
            m = res["choices"][0]["message"]
            calls = m.get("tool_calls") or []
            msgs.append({"role": "assistant", "content": m.get("content") or "", **({"reasoning_content": m["reasoning_content"]} if m.get("reasoning_content") else {}), **({"tool_calls": calls} if calls else {})})
            if not calls:
                msgs.append(U("Continue. Use the tools, and call finish when you are done."))
                continue
            for c in calls:
                tool_calls += 1
                fname = c["function"]["name"]
                try:
                    a = json.loads(c["function"].get("arguments") or "{}")
                    if fname == "list_files":
                        out = "\n".join(sorted(os.path.relpath(os.path.join(d, f), ws) for d, _, fs in os.walk(ws) for f in fs if "__pycache__" not in d))
                    elif fname == "read_file":
                        with open(safe(ws, a["path"])) as f:
                            out = f.read()[:20000]
                    elif fname == "write_file":
                        full = safe(ws, a["path"])
                        os.makedirs(os.path.dirname(full), exist_ok=True)
                        with open(full, "w") as f:
                            f.write(a["content"])
                        out = f"wrote {len(a['content'])} bytes"
                    elif fname == "run_tests":
                        out = run_py_tests(ws)[1]
                    elif fname == "finish":
                        final = a.get("answer", "")
                        out = "done"
                    else:
                        out = f"unknown tool {fname}"
                except Exception as e:  # noqa: BLE001
                    out = f"error: {e}"
                msgs.append({"role": "tool", "tool_call_id": c.get("id", "x"), "content": out})
            if final is not None:
                break
        if answer_key:
            rid, host, lat = answer_key
            passed = final is not None and rid in final and host in final and str(lat) in final.replace(",", "")
        else:
            visible, _ = run_py_tests(ws)
            hidden, hout = run_py_tests(ws, task.get("hidden"))
            passed = visible and hidden
            if task["files"].get("test_report.py") and passed:
                with open(os.path.join(ws, "test_report.py")) as f:
                    passed = "json" in f.read()
        results[name] = {"pass": passed, "turns": turns, "tool_calls": tool_calls, "completion_tokens": comp_tokens, "read_s": round(read_ms / 1000, 1), "write_s": round(write_ms / 1000, 1), "read_tokens": read_n, "seconds": round(time.time() - t0, 1), "finished": final is not None, "error": err, "answer": (final or "")[:300]}
        log(f"agent {name:18s} {'PASS' if passed else 'FAIL'} turns={turns} calls={tool_calls} tok={comp_tokens} read={read_ms / 1000:.0f}s/{read_n} write={write_ms / 1000:.0f}s {time.time() - t0:.0f}s {err or ''}")
        shutil.rmtree(ws, ignore_errors=True)
    return results


# ---------------- needle ----------------
SUBJ = ["The committee", "A local farmer", "The new library", "Our neighbor", "The river authority", "A visiting scholar", "The night shift", "The bakery on Elm Street", "The old lighthouse keeper", "A group of students"]
VERB = ["reviewed", "repainted", "discussed", "postponed", "catalogued", "inspected", "celebrated", "measured", "rebuilt", "described"]
OBJ = ["the annual budget", "the eastern fence", "a set of maps", "the spring festival", "seventeen crates of apples", "the drainage plan", "an unusual comet", "the bridge railings", "a collection of letters", "the weather records"]
TAIL = ["before the rain started.", "with great care.", "late into the evening.", "despite the cold.", "for the third time this year.", "while the town slept.", "in front of a small crowd.", "without much fuss.", "as planned.", "after a long debate."]


def filler(rng, n_sent):
    return " ".join(f"{rng.choice(SUBJ)} {rng.choice(VERB)} {rng.choice(OBJ)} {rng.choice(TAIL)}" for _ in range(n_sent))


def run_needle(model, sampling, sizes, trials, max_tokens, log, extra=None):
    out = []
    colors = ["crimson", "teal", "amber", "violet", "olive", "indigo"]
    per_sent = None
    for size in sizes:
        for t in range(trials):
            rng = random.Random(size * 100 + t)
            if per_sent is None:
                per_sent = tokenize(model, filler(random.Random(1), 200)) / 200
            n = int(size / per_sent)
            sents = filler(rng, n).split(". ")
            picks = rng.sample(colors, 3)
            codes = {c: str(rng.randint(100000, 999999)) for c in picks}
            for depth, c in zip([0.12, 0.5, 0.88], picks):
                pos = int(len(sents) * depth)
                sents.insert(pos, f"Note for the archive: the access code for the {c} vault is {codes[c]}")
            doc = ". ".join(sents)
            q = f"Session {time.time_ns()}.\n{doc}\n\nQuestion: according to the text above, what are the access codes for the {', '.join(picks)} vaults? Reply with one line per vault as 'color: code'."
            res = chat(model, [U(q)], None, max_tokens, sampling, extra=extra)
            if "error" in res:
                found, content, tm = 0, res["error"], {}
            else:
                content = res["choices"][0]["message"].get("content") or ""
                found = sum(1 for c in picks if re.search(rf"{c}\W+.*?{codes[c]}", content, re.I))
                tm = res.get("timings") or {}
            row = {"size": size, "trial": t, "found": found, "of": 3, "prompt_tokens": (res.get("usage") or {}).get("prompt_tokens"), "prefill_tps": tm.get("prompt_per_second"), "prefill_s": (tm.get("prompt_ms") or 0) / 1000, "decode_tps": tm.get("predicted_per_second"), "completion_tokens": tm.get("predicted_n"), "wall": res.get("wall"), "content": content[:200]}
            out.append(row)
            log(f"needle {size:>7} t{t} found {found}/3 prompt={row['prompt_tokens']} prefill={row['prefill_tps'] or 0:.0f} tok/s ttft={row['prefill_s']:.1f}s decode={row['decode_tps'] or 0:.1f} tok/s")
    return out


# ---------------- speed ----------------
CODE = open(__file__).read()


def run_speed(model, sampling, log, extra=None):
    rows = []
    rng = random.Random(99)
    for size in [2048, 8192, 32768]:
        per = tokenize(model, filler(random.Random(1), 200)) / 200
        doc = filler(rng, int(size / per))
        res = chat(model, [U(f"Session {time.time_ns()}.\n" + doc + "\n\nSummarize the text above in about 150 words.")], None, 400, sampling, extra=extra)
        tm = res.get("timings") or {}
        row = {"test": f"summary_{size}", "prompt_tokens": (res.get("usage") or {}).get("prompt_tokens"), **{k: tm.get(k) for k in ["prompt_per_second", "prompt_ms", "predicted_per_second", "predicted_n", "draft_n", "draft_n_accepted"]}, "error": res.get("error")}
        rows.append(row)
        log(f"speed {row['test']:16s} prompt={row['prompt_tokens']} prefill={row['prompt_per_second'] or 0:.0f} tok/s decode={row['predicted_per_second'] or 0:.1f} tok/s draft={row.get('draft_n_accepted')}/{row.get('draft_n')}")
    snippet = CODE[:9000]
    for name, prompt in [("code_rewrite", f"Rewrite this Python file exactly, only renaming the function `chat` to `post_chat` everywhere. Output the full file in one code block.\n\n```python\n{snippet}\n```"), ("fresh_code", "Write a complete Python module implementing an LRU cache with TTL expiry, thread safety, and unit tests using unittest. Output only code.")]:
        res = chat(model, [U(f"Session {time.time_ns()}.\n" + prompt)], None, 1500, sampling, extra=extra)
        tm = res.get("timings") or {}
        row = {"test": name, "prompt_tokens": (res.get("usage") or {}).get("prompt_tokens"), **{k: tm.get(k) for k in ["prompt_per_second", "prompt_ms", "predicted_per_second", "predicted_n", "draft_n", "draft_n_accepted"]}, "error": res.get("error")}
        rows.append(row)
        log(f"speed {name:16s} decode={row['predicted_per_second'] or 0:.1f} tok/s n={row['predicted_n']} draft={row.get('draft_n_accepted')}/{row.get('draft_n')}")
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--suites", default="speed,tools,agent,needle")
    ap.add_argument("--mode", choices=["think", "nothink", "raw"], default="think")
    ap.add_argument("--out", required=True)
    ap.add_argument("--max-tokens", type=int, default=8192)
    ap.add_argument("--repeats", type=int, default=1)
    ap.add_argument("--needle-sizes", default="16000,64000,128000")
    ap.add_argument("--needle-trials", type=int, default=2)
    ap.add_argument("--agent-turns", type=int, default=20)
    ap.add_argument("--only", default="")
    ap.add_argument("--effort", default="", help="chat_template_kwargs.reasoning_effort; empty keeps the template default")
    ap.add_argument("--preamble", type=int, default=0, help="filler sentences before the agent system prompt; 1000 is about 12K tokens")
    ap.add_argument("--sampling", default="{}", help="JSON sampling fields for raw mode")
    a = ap.parse_args()
    if a.mode == "think":
        sampling = {"temperature": 1.0, "top_p": 0.95, "top_k": 20, "min_p": 0.0, "presence_penalty": 0.0}
    elif a.mode == "nothink":
        sampling = {"temperature": 0.7, "top_p": 0.8, "top_k": 20, "min_p": 0.0, "presence_penalty": 1.5, "chat_template_kwargs": {"enable_thinking": False}}
    else:
        sampling = json.loads(a.sampling)
    if a.effort:
        sampling["chat_template_kwargs"] = {**sampling.get("chat_template_kwargs", {}), "reasoning_effort": a.effort}
    logf = open(a.out + ".log", "a")

    def log(s):
        line = f"{time.strftime('%H:%M:%S')} {s}"
        print(line, flush=True)
        logf.write(line + "\n")
        logf.flush()

    result = {"model": a.model, "mode": a.mode, "sampling": sampling, "started": time.strftime("%Y-%m-%dT%H:%M:%S")}
    if os.path.exists(a.out):
        result = json.load(open(a.out)) | {k: result[k] for k in ["model", "mode", "sampling"]}
    warm = chat(a.model, [U("Say hi.")], None, 64, sampling)
    log(f"warm-up {warm.get('wall', 0):.1f}s {warm.get('error', '')}")
    suites = a.suites.split(",")
    only = [x for x in a.only.split(",") if x]
    for s in suites:
        log(f"=== {a.model} {a.mode} {s}")
        if s == "tools":
            result["tools"] = run_tools(a.model, sampling, a.max_tokens, a.repeats, log)
            log(f"tools summary {result['tools']['summary']}")
        elif s == "agent":
            result["agent"] = run_agent(a.model, sampling, a.max_tokens, a.agent_turns, os.path.dirname(os.path.abspath(a.out)), log, only, f"Session {time.time()}. Project notes follow.\n" + filler(random.Random(7), a.preamble) + "\n\n" if a.preamble else "")
        elif s == "needle":
            result["needle"] = run_needle(a.model, sampling, [int(x) for x in a.needle_sizes.split(",")], a.needle_trials, a.max_tokens, log)
        elif s == "speed":
            result["speed"] = run_speed(a.model, sampling, log)
        json.dump(result, open(a.out, "w"), indent=1)
    log("done")


if __name__ == "__main__":
    main()
