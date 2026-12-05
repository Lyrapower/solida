import {renderPng,evalPipe} from '../lib/index.mjs';
import {writeFileSync} from 'node:fs';
const ops=['add','cut','intersect'];
const results=[];
for(const op of ops){
 const code=`a = box(2,2,2) | ${op}(cyl(0.7,3))`;
 const r=await evalPipe(code,{strict:true}); results.push({op,code,result:r});
 if(r.ok)writeFileSync(`assets/solida-${op}.png`,await renderPng(code,512,{strict:true}));
}
writeFileSync('audit/boolean-smoke.json',JSON.stringify(results,null,2));
