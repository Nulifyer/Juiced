"""Harder agent tasks for eval.py: precise specs, thin visible tests, wider hidden checks. `python3 hard_tasks.py` proves each is solvable and starts out failing."""
HARD = {
    "expr_eval": {
        "prompt": "Implement evaluate() in expr.py so it meets its docstring. The visible tests cover only part of it, so check the rest yourself. Call finish when done.",
        "files": {
            "expr.py": '''def evaluate(text: str, names: dict | None = None) -> float:
    """Evaluate an arithmetic expression without using eval, exec, compile or ast.

    - numbers: 12, 3.5, .5, 1e3, 2.5E-2
    - operators, loosest to tightest: + and -, then * / and %, then unary + and -, then **
    - ** is right-associative and binds tighter than a unary minus on its left:
      -2**2 is -4, 2**-1 is 0.5, 2**3**2 is 512
    - parentheses, and names looked up in `names`
    - functions min(...) and max(...) with one or more arguments, and abs(x)
    - spaces and tabs are ignored between tokens
    - ValueError for any malformed input: empty text, a missing or extra operand or
      parenthesis, an unknown character, an unknown name or function, a wrong argument count
    - division or modulo by zero raises ZeroDivisionError
    """
    raise NotImplementedError
''',
            "test_expr.py": "from expr import evaluate\nassert evaluate('1 + 2 * 3') == 7\nassert evaluate('(1 + 2) * 3') == 9\nassert evaluate('-2**2') == -4\nassert evaluate('x / 4', {'x': 10}) == 2.5\nassert evaluate('max(1, 2, 3)') == 3\nprint('ok')\n",
        },
        "hidden": '''from expr import evaluate as e
for text, want in {"2**3**2": 512, "2**-1": 0.5, "10 - 4 - 3": 3, "7 % 4 * 2": 6, "--3": 3, "2 * -3": -6, ".5 + 1e3": 1000.5, "2.5E-2*4": 0.1, "min(4, abs(-3), 2+2)": 3, "-(2+3)**2": -25, "max(1,min(5,3))": 3, "\\t8 / 2 / 2 ": 2, "-2**-2": -0.25}.items():
    assert abs(e(text) - want) < 1e-9, (text, e(text))
assert e("a_1*b", {"a_1": 3, "b": 2}) == 6
for bad in ["", "  ", "1 +", "(1", "1)", "1 2", "2 $ 3", "foo", "foo(1)", "abs(1,2)", "max()", "()", "1,2", "* 3", "1..2", "min(1,)", "abs"]:
    try:
        got = e(bad)
    except ValueError:
        continue
    raise AssertionError((bad, got))
for bad in ["1/0", "1 % 0"]:
    try:
        e(bad)
    except ZeroDivisionError:
        continue
    raise AssertionError(bad)
source = open("expr.py").read().split('"""')[-1]
import re
assert not re.search(r"(?<![\\w.])(eval|exec|compile)\\(", source) and "import ast" not in source
''',
    },
    "billing": {
        "prompt": "Customers report three billing problems: (1) a subscription that starts on the 31st drifts to an earlier day after a short month and never goes back; (2) split invoices do not always add up to the invoice total; (3) a discount is sometimes applied to tax. README.md describes the intended rules. Find and fix the causes, keep the public functions and their signatures, add a regression test for each problem in test_billing.py, then call finish.",
        "files": {
            "README.md": "# Billing rules\n\n- All money is integer cents.\n- A subscription bills on its start day each month. In a month without that day it bills on the last day of the month, and later months return to the start day.\n- `invoice(lines, discount_pct, tax_pct)`: the discount applies to the sum of the lines; tax applies to the discounted sum. Each step rounds half up to a whole cent.\n- `split(total, weights)`: shares are proportional to the weights, are whole cents and always sum to the total. Each share starts as the exact share rounded down; left-over cents go one each to the shares with the largest fractional parts, earlier shares first on a tie. A share with weight 0 gets 0.\n",
            "schedule.py": "import calendar\nfrom datetime import date\n\n\ndef next_month(d):\n    year, month = (d.year + 1, 1) if d.month == 12 else (d.year, d.month + 1)\n    return date(year, month, min(d.day, calendar.monthrange(year, month)[1]))\n\n\ndef billing_dates(start, count):\n    \"\"\"The first `count` billing dates, beginning with the start date.\"\"\"\n    out = [start]\n    while len(out) < count:\n        out.append(next_month(out[-1]))\n    return out[:count]\n",
            "money.py": "def percent(cents, pct):\n    return round(cents * pct / 100)\n\n\ndef split(total, weights):\n    whole = sum(weights)\n    return [round(total * w / whole) for w in weights]\n",
            "invoice.py": "from money import percent\n\n\ndef invoice(lines, discount_pct=0, tax_pct=0):\n    subtotal = sum(lines)\n    tax = percent(subtotal, tax_pct)\n    discount = percent(subtotal + tax, discount_pct)\n    return {'subtotal': subtotal, 'discount': discount, 'tax': tax, 'total': subtotal - discount + tax}\n",
            "test_billing.py": "from datetime import date\nfrom invoice import invoice\nfrom money import split\nfrom schedule import billing_dates\nassert billing_dates(date(2026, 1, 15), 3) == [date(2026, 1, 15), date(2026, 2, 15), date(2026, 3, 15)]\nassert split(100, [1, 1]) == [50, 50]\nassert invoice([1000, 500])['total'] == 1500\nprint('ok')\n",
        },
        "hidden": '''from datetime import date
from invoice import invoice
from money import split
from schedule import billing_dates
d = billing_dates(date(2027, 10, 31), 6)
assert d == [date(2027, 10, 31), date(2027, 11, 30), date(2027, 12, 31), date(2028, 1, 31), date(2028, 2, 29), date(2028, 3, 31)], d
assert billing_dates(date(2026, 5, 1), 0) == []
assert split(100, [1, 1, 1]) == [34, 33, 33], split(100, [1, 1, 1])
assert split(5, [1, 0, 1]) == [3, 0, 2], split(5, [1, 0, 1])
assert split(1000, [1, 2, 4]) == [143, 286, 571], split(1000, [1, 2, 4])
assert split(10**17 + 1, [1, 1]) == [5 * 10**16 + 1, 5 * 10**16]
i = invoice([1000, 500], 10, 20)
assert i == {"subtotal": 1500, "discount": 150, "tax": 270, "total": 1620}, i
i = invoice([50], 1, 0)
assert i["discount"] == 1 and i["total"] == 49, i
i = invoice([250], 0, 1)
assert i["tax"] == 3, i
''',
    },
    "job_runner": {
        "prompt": "Finish runner.py so Runner meets its docstrings. Other code relies on the exact order and on the error types. The visible tests cover only the basics. Call finish when done.",
        "files": {
            "runner.py": '''class CycleError(Exception):
    """Raised by run() when jobs depend on each other in a loop. `jobs` holds their names, sorted."""

    def __init__(self, jobs):
        super().__init__(", ".join(jobs))
        self.jobs = jobs


class Runner:
    def add(self, name, action, needs=(), priority=0, retries=0):
        """Register a job. ValueError if the name is already registered.
        `needs` may name jobs that are added later."""
        raise NotImplementedError

    def run(self):
        """Run every job once and return {name: status} in the order the jobs were settled.

        - KeyError, before anything runs, if a job needs a name that was never added.
        - CycleError, before anything runs, listing only jobs that are on a loop, not
          jobs that merely depend on one.
        - Among jobs whose needs are all settled, the highest priority runs next; ties go
          to the job added first. The choice is made again after every job.
        - action() is called with no arguments. If it raises an Exception it is tried again
          at once, up to `retries` more times. Status "ok" or "failed".
        - A job with any need that is "failed" or "skipped" is not run: its status is
          "skipped". It is settled in its normal turn.
        """
        raise NotImplementedError
''',
            "test_runner.py": "from runner import Runner\nlog = []\nr = Runner()\nr.add('b', lambda: log.append('b'), needs=['a'])\nr.add('a', lambda: log.append('a'))\nassert r.run() == {'a': 'ok', 'b': 'ok'}\nassert log == ['a', 'b']\nprint('ok')\n",
        },
        "hidden": '''from runner import CycleError, Runner
log = []
def job(name, fails=0):
    left = [fails]
    def act():
        log.append(name)
        if left[0]:
            left[0] -= 1
            raise RuntimeError(name)
    return act
r = Runner()
r.add("low", job("low"))
r.add("root", job("root"), priority=1)
r.add("urgent", job("urgent"), needs=["root"], priority=9)
r.add("mid", job("mid"), priority=1)
r.add("flaky", job("flaky", 2), retries=2)
r.add("bad", job("bad", 9), retries=1, priority=5)
r.add("child", job("child"), needs=["bad", "low"], priority=7)
r.add("grand", job("grand"), needs=["child"], priority=7)
out = r.run()
assert list(out.items()) == [("bad", "failed"), ("root", "ok"), ("urgent", "ok"), ("mid", "ok"), ("low", "ok"), ("child", "skipped"), ("grand", "skipped"), ("flaky", "ok")], out
assert log == ["bad", "bad", "root", "urgent", "mid", "low", "flaky", "flaky", "flaky"], log
try:
    r.add("low", job("low"))
    raise SystemExit("duplicate allowed")
except ValueError:
    pass
log.clear()
r = Runner()
r.add("free", job("free"))
r.add("x", job("x"), needs=["y"])
r.add("y", job("y"), needs=["x"])
r.add("after", job("after"), needs=["x"])
r.add("self", job("self"), needs=["self"])
try:
    r.run()
    raise SystemExit("cycle allowed")
except CycleError as error:
    assert list(error.jobs) == ["self", "x", "y"], error.jobs
assert log == []
r = Runner()
r.add("free", job("free"))
r.add("q", job("q"), needs=["nope"])
try:
    r.run()
    raise SystemExit("missing need allowed")
except KeyError:
    pass
assert log == []
''',
    },
}

SOLUTIONS = {
    "expr_eval": {"expr.py": r'''import re
T = re.compile(r"[ \t]*(?:((?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)|([A-Za-z_]\w*)|(\*\*|[-+*/%(),]))")
def evaluate(text, names=None):
    toks, i, text = [], 0, text.rstrip(" \t")
    while i < len(text):
        m = T.match(text, i)
        if not m: raise ValueError(text)
        toks.append((m.lastindex, m.group(m.lastindex))); i = m.end()
    p = 0
    def peek(): return toks[p][1] if p < len(toks) and toks[p][0] == 3 else None
    def eat(s):
        nonlocal p
        if peek() != s: raise ValueError(text)
        p += 1
    def add():
        nonlocal p
        v = mul()
        while peek() in ("+", "-"):
            o = peek(); p += 1; w = mul(); v = v + w if o == "+" else v - w
        return v
    def mul():
        nonlocal p
        v = un()
        while peek() in ("*", "/", "%"):
            o = peek(); p += 1; w = un(); v = v * w if o == "*" else v / w if o == "/" else v % w
        return v
    def un():
        nonlocal p
        if peek() in ("+", "-"):
            o = peek(); p += 1; v = un(); return -v if o == "-" else v
        v = atom()
        if peek() == "**": p += 1; return v ** un()
        return v
    def atom():
        nonlocal p
        if p >= len(toks): raise ValueError(text)
        k, s = toks[p]
        if k == 1: p += 1; return float(s)
        if k == 2:
            p += 1
            if peek() == "(":
                eat("("); a = [add()]
                while peek() == ",": p += 1; a.append(add())
                eat(")")
                if s in ("min", "max"): return {"min": min, "max": max}[s](a)
                if s == "abs" and len(a) == 1: return abs(a[0])
                raise ValueError(s)
            if s not in (names or {}): raise ValueError(s)
            return names[s]
        eat("("); v = add(); eat(")"); return v
    v = add()
    if p != len(toks): raise ValueError(text)
    return v
'''},
    "billing": {
        "schedule.py": "import calendar\nfrom datetime import date\ndef billing_dates(start, count):\n    out = []\n    for i in range(count):\n        y, m = divmod(start.year * 12 + start.month - 1 + i, 12)\n        out.append(date(y, m + 1, min(start.day, calendar.monthrange(y, m + 1)[1])))\n    return out\n",
        "money.py": "def percent(c, p):\n    from fractions import Fraction\n    return int((Fraction(c) * Fraction(str(p)) / 100 + Fraction(1, 2)) // 1)\ndef split(total, weights):\n    s = sum(weights)\n    out = [total * w // s for w in weights]\n    for i in sorted(range(len(out)), key=lambda i: -(total * weights[i] % s))[:total - sum(out)]:\n        out[i] += 1\n    return out\n",
        "invoice.py": "from money import percent\ndef invoice(lines, discount_pct=0, tax_pct=0):\n    s = sum(lines); d = percent(s, discount_pct); t = percent(s - d, tax_pct)\n    return {'subtotal': s, 'discount': d, 'tax': t, 'total': s - d + t}\n",
    },
    "job_runner": {"runner.py": '''class CycleError(Exception):
    def __init__(self, jobs):
        self.jobs = jobs
class Runner:
    def __init__(self): self.j = {}
    def add(self, name, action, needs=(), priority=0, retries=0):
        if name in self.j: raise ValueError(name)
        self.j[name] = (action, list(needs), priority, retries)
    def run(self):
        j = self.j
        for a, n, p, r in j.values():
            for x in n:
                if x not in j: raise KeyError(x)
        def reach(s):
            seen, todo = set(), list(j[s][1])
            while todo:
                x = todo.pop()
                if x not in seen: seen.add(x); todo += j[x][1]
            return seen
        loop = sorted(n for n in j if n in reach(n))
        if loop: raise CycleError(loop)
        out = {}
        while len(out) < len(j):
            n = max((n for n in j if n not in out and all(x in out for x in j[n][1])), key=lambda n: j[n][2])
            act, needs, _, tries = j[n]
            if any(out[x] != "ok" for x in needs): out[n] = "skipped"; continue
            for _ in range(tries + 1):
                try: act(); out[n] = "ok"; break
                except Exception: out[n] = "failed"
        return out
'''},
}

if __name__ == "__main__":
    import os, subprocess, sys, tempfile
    for name, task in HARD.items():
        for solved in (False, True):
            with tempfile.TemporaryDirectory() as ws:
                for path, text in {**task["files"], **(SOLUTIONS[name] if solved else {}), "_hidden.py": task["hidden"]}.items():
                    open(os.path.join(ws, path), "w").write(text)
                visible = [f for f in task["files"] if f.startswith("test_")][0]
                codes = [subprocess.run([sys.executable, f], cwd=ws, capture_output=True, text=True) for f in (visible, "_hidden.py")]
                print(name, "solved" if solved else "initial", [c.returncode for c in codes], codes[1].stderr[-160:] if solved else "")
