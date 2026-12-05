import json,sys,glob
from collections import Counter
tot=Counter(); n=0; mx=0
for f in sys.argv[1:]:
    for r in json.load(open(f)):
        n+=1; ev=r["exact_vol"]; p=r.get("part")
        if ev==0:
            k = "empty-but-volume" if p and p.get("volume",0)>0 else "empty-ok"
        elif r.get("parse_error") or not p: k="no-result:"+(r.get('stdout','')[:60])
        elif abs(p["volume"]-ev)>1e-9*max(1,ev): k="vol>1e-9"
        elif not p["watertight"]: k="nwt"
        elif r.get("tm") and not r["tm"]["watertight"]: k="ok, STL edge-contact (trimesh nwt)"
        else: k="ok"
        if ev>0 and p: mx=max(mx,abs(p["volume"]-ev)/ev)
        tot[k]+=1
print(n, dict(tot), "max_rel_err", mx)
