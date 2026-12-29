"""summary.py <out dir>: time to done and tasks solved per run of compare.sh."""
import glob, json, os, sys
for path in sorted(glob.glob(sys.argv[1] + "/*-[0-9].json")):
    a = json.load(open(path)).get("agent", {})
    print(f"{os.path.basename(path):22s} {sum(t['pass'] for t in a.values())}/{len(a)} {sum(t['seconds'] for t in a.values()):6.0f}s read {sum(t['read_s'] for t in a.values()):5.0f}s write {sum(t['write_s'] for t in a.values()):5.0f}s tok {sum(t['completion_tokens'] for t in a.values()):6d}  " + " ".join(f"{n[:6]}:{t['seconds']:.0f}{'' if t['pass'] else 'X'}{'!' if t['error'] else ''}" for n, t in a.items()))
