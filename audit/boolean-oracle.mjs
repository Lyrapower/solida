import assert from 'node:assert/strict';
import {evalPipe} from '../lib/index.mjs';
import {writeFileSync} from 'node:fs';
const rows=[];
for(const s of [0.001,1,1000])for(const d of [0,0.5,1,1.999999,2,2.000001,3])for(const op of ['add','cut','intersect']){
 const overlap=Math.max(0,2-d)*4*s**3;
 const expected=op==='add'?16*s**3-overlap:op==='cut'?8*s**3-overlap:overlap;
 const code=`a = box(${2*s},${2*s},${2*s}) | ${op}(box(${2*s},${2*s},${2*s}) | move(${d*s},0,0))`;
 let r; try {r=await evalPipe(code,{strict:true});} catch(e){r={ok:false,text:String(e)};}
 const vol=Object.values(r.parts??{}).reduce((n,p)=>n+p.volume,0);
 const pass=r.ok&&Math.abs(vol-expected)<=Math.max(1e-15,1e-6*s**3);
 rows.push({s,d,op,expected,vol,ok:r.ok,pass,text:r.text});
}
writeFileSync('audit/analytic-boxes.json',JSON.stringify(rows,null,2));
console.log(JSON.stringify({cases:rows.length,pass:rows.filter(r=>r.pass).length,fail:rows.filter(r=>!r.pass).length}));
