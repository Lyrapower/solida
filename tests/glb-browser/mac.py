"""Bundle the same browser probe and real export fixtures into one offline HTML file."""
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import sys

here=Path(__file__).resolve().parent
deps=here/'node_modules'
source=Path(sys.argv[1])
output=Path(sys.argv[2])
output.mkdir()
inputs=[]
for runtime in ['node','native']:
    for name in ['connected-mm-1-single','connected-m-1-scene','missing','scale','crack','collapse','stretch']:
        data=(source/(runtime+'-matrix')/(name+'.glb')).read_bytes()
        inputs.append(dict(name=runtime+'-'+name+'.glb',negative=not name.startswith('connected-'),
                           sha256=hashlib.sha256(data).hexdigest(),bytes=base64.b64encode(data).decode()))
bundle=subprocess.check_output([deps/'.bin/esbuild','connected.mjs','--bundle','--minify','--legal-comments=inline'],
                               cwd=here,text=True)
scripts=[(deps/p).read_text() for p in ('babylonjs/babylon.js','babylonjs-loaders/babylon.glTF2FileLoader.min.js')]
revision=subprocess.check_output(['git','rev-parse','HEAD'],cwd=here,text=True).strip()
scripts.extend([bundle,'window.payload='+json.dumps(dict(source=revision,inputs=inputs)),(here/'mac.js').read_text()])
html="""<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src blob: data:; img-src blob: data:">
<title>Solida · GPU inspection</title>
<style>body{background:#0d141c;color:#e7edf0;max-width:780px;margin:10vh auto;padding:24px;font:18px/1.6 system-ui}
strong,a{color:#7ae4d2}h1{font-weight:400;font-size:clamp(30px,6vw,54px);letter-spacing:-.04em}
pre{white-space:pre-wrap;overflow-wrap:anywhere;font:14px/1.7 monospace}canvas{display:none}
img{width:23%;margin:1%}p{color:#adc0cf}</style>
<strong>SOLIDA　 /　 PRECISION LAB</strong>
<h1>Two steps. One surface.</h1>
<p>10 pm steps · 100 mm separation · WebGL 2 · local only</p>
<h2 id="state">Running the two engines…</h2><pre id="details"></pre>
<div id="views"></div><a id="save" hidden>Save evidence JSON</a>
<p>Hardware identification is browser-reported. A software or unidentified renderer cannot qualify.</p>
"""
for script in scripts:
    html+='<script>'+script.replace('</script','<\\/script')+'\n</script>\n'
(output/'Solida-Mac.html').write_text(html)
for pkg,filename in [('three','LICENSE'),('babylonjs','license.md'),('babylonjs','NOTICE.md'),('babylonjs-loaders','license.md')]:
    (output/(pkg+'-'+filename)).write_bytes((deps/pkg/filename).read_bytes())
