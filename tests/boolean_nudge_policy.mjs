import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import {loadSculta,evalPipe,exportMesh} from '../lib/index.mjs';
const marker=/SCULTA_BOOLEAN_APPROXIMATE/;
const corner='p=box(2,2,2)|add(box(1,1,1),at=(1.5,1.5,1.5))';
const exact='p=box(2,2,2)|add(box(2,2,2),at=(1,0,0))';
const bytes=await readFile(new URL('../wasm/sculta.wasm',import.meta.url));
const module=await WebAssembly.compile(bytes);
const engine=await loadSculta(module,{fresh:true});
assert.equal(engine.exports.sculta_boolean_nudge_policy_version(),2);
const session=engine.createSession();
try {
  assert.throws(()=>session.eval(corner,{strict:true}),marker);
  assert.deepEqual(Object.keys(session.inspect().parts),[]);
  const o=session.eval(corner,{strict:false});
  assert.equal(o.ok,true); assert.equal(o.boolean_approximate,true); assert(o.warnings.some(w=>marker.test(w)));
  assert.throws(()=>session.eval(exact,{strict:true}),marker);
  assert.throws(()=>session.exportBytes('stl'),marker);
  assert.equal(session.inspect().boolean_approximate,true);
} finally {session.free();}
const o=await evalPipe(exact,{wasm:module,strict:true});
assert.equal(o.boolean_approximate,false); assert.equal(o.parts.p.volume,12);
await assert.rejects(exportMesh(corner,'stl',{wasm:module,strict:false}),marker);
const stl=await exportMesh(exact,'stl',{wasm:module,strict:true}); assert(stl.length>84);
console.log('fresh WASM policy / rollback / byte export smoke executed');
