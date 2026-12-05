import json, statistics, sys
cases = {c["id"]: c for c in json.load(open("cases.json"))}
rows = {}
for k in ["mr", "bm", "mb"]:
    for line in open(f"out_{k}.jsonl"):
        r = json.loads(line); rows.setdefault(r["id"], {})[r["kernel"]] = r
kernels = ["manifold-rust 0.19.6", "boolmesh 0.2.3", "meshbool (git 28d2925)"]
def verdict(c, r):
    if r["status"] != "ok":
        return r["status"]
    ex = c["exact"]
    if ex is None:
        return "ok" if r["closed"] else "open"
    tol = c.get("tol", 1e-9 * max(1.0, abs(ex)))
    if ex == 0:
        return "ok" if abs(r["vol"]) <= tol and r["closed"] else ("empty-but-volume" if abs(r["vol"]) > tol else "open")
    if abs(r["vol"] - ex) > tol:
        return "wrong-volume"
    return "ok" if r["closed"] else "open"
out = {}
for group in ["fuzz", "matrix", "mast"]:
    for k in kernels:
        ids = [i for i in cases if i.startswith(group)]
        v = [verdict(cases[i], rows[i][k]) for i in ids]
        us = [rows[i][k]["us"] for i in ids]
        cnt = {x: v.count(x) for x in sorted(set(v))}
        out.setdefault(group, {})[k] = {"cases": len(ids), "verdicts": cnt, "median_us": statistics.median(us), "total_ms": round(sum(us) / 1000, 1)}
        print(f"{group:7s} {k:24s} {cnt}  median {statistics.median(us):.0f} us  total {sum(us)/1000:.1f} ms")
for i in [i for i in cases if i.startswith("mast")]:
    print(i, {k: (rows[i][k].get("vol"), rows[i][k].get("closed"), rows[i][k].get("tris"), rows[i][k]["us"]) for k in kernels})
bad = {}
for k in kernels:
    bad[k] = [(i, verdict(cases[i], rows[i][k]), rows[i][k].get("vol"), cases[i]["exact"], rows[i][k].get("error")) for i in cases if verdict(cases[i], rows[i][k]) != "ok"][:6]
json.dump({"summary": out, "examples_not_ok": bad}, open("summary.json", "w"), indent=1, default=str)
for k in kernels:
    for b in bad[k][:4]: print("  ", k, b)
