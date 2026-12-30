// Scoped readback: physical mm/m staircase, not a general glTF validator.
// Same CC0 reconstruction as obj_precision_smoke.mjs (not STEP import).
import { loadForma } from '../lib/index.mjs';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const command = process.argv[2] ? resolve(process.argv[2]) : process.execPath;
const prefix = process.argv[2] ? [] : [join(root, 'bin/forma.mjs')];
const xs = [10,20,30,40];
const thin = [0,0.001,0.00101,0.0010101,0.00101011];
const thick = [0,0.005,0.010,0.015,0.020];
const m = Math.fround;
const metric = (x) => m(x / 1000);
const close = (a,b) => Math.abs(a-b) <= 1e-15;
function source(unit,heights,scene,omit=false,offset=0) {
  const factor=unit==='mm'?1:0.001;
  const f=x=>Number((x*factor).toPrecision(15)).toString();
  const points=[[0,0]];
  for (let i=0; i<xs.length; i++) {
    if (omit && i===3) continue;
    points.push([xs[i],heights[i]],[xs[i],heights[i+1]]);
  }
  points.push([60,heights[omit?3:4]],[60,40],[0,40]);
  return 'units("'+unit+'")\npart = extrude2d(['+points.map(p=>'('+[p[0],p[1]+offset].map(f).join(',')+')').join(',')+'],0,'+f(10)+')\n'
    +(scene?'control = box('+[1,1,1].map(f).join(',')+',at=('+[100,100,100].map(f).join(',')+'))\n':'');
}
function obj(path,unit) {
  const factor=unit==='mm'?0.001:1;
  const ls=readFileSync(path,'utf8').split(/\r?\n/);
  return {
    points:ls.filter(l=>l.startsWith('v ')).map(l=>l.split(/\s+/).slice(1).map(x=>Number(x)*factor)),
    faces:ls.filter(l=>l.startsWith('f ')).map(l=>l.slice(2)),
  };
}
function equalObj(a,b) {
  assert.deepEqual(a.faces,b.faces,'OBJ face connectivity differs');
  assert.equal(a.points.length,b.points.length,'OBJ vertex count');
  a.points.forEach((v,i)=>assert.ok(v.length===3 && v.every((x,j)=>Number.isFinite(x) && close(x,b.points[i][j])), 'OBJ physical coordinates differ'));
}
function triangles(path,scene) {
  const b=readFileSync(path);
  assert.ok(b.length>=28 && b.length<1024*1024 && b.toString('ascii',0,4)==='glTF');
  assert.equal(b.readUInt32LE(4),2); assert.equal(b.readUInt32LE(8),b.length);
  const jn=b.readUInt32LE(12), bn=b.readUInt32LE(20+jn);
  assert.ok(jn%4===0 && bn%4===0 && b.toString('ascii',16,20)==='JSON' && b.readUInt32LE(24+jn)===0x004e4942 && 28+jn+bn===b.length);
  const d=JSON.parse(b.toString('utf8',20,20+jn)), bin=b.subarray(28+jn);
  assert.equal(d.asset.version,'2.0');
  assert.ok(d.buffers.length===1 && !d.buffers[0].uri && !d.extensionsRequired?.length);
  function read(i,pos) {
    const a=d.accessors[i],v=d.bufferViews[a.bufferView],w=pos?12:({5123:2,5125:4})[a.componentType];
    assert.ok(w && v.buffer===0 && !a.sparse && !a.normalized && !v.byteStride && !a.extensions && !v.extensions);
    assert.ok(pos?a.componentType===5126 && a.type==='VEC3':a.type==='SCALAR');
    const base=v.byteOffset??0,off=a.byteOffset??0;
    assert.ok([base,off,a.count,v.byteLength].every(x=>Number.isSafeInteger(x)&&x>=0)&&a.count>0 && off+a.count*w<=v.byteLength && base+v.byteLength<=d.buffers[0].byteLength && d.buffers[0].byteLength<=bin.length);
    return Array.from({length:a.count},(_,k)=>pos?[0,4,8].map(z=>bin.readFloatLE(base+off+k*w+z)):bin.readUIntLE(base+off+k*w,w));
  }
  // These fixtures have only root mesh nodes, translations only.
  const nodes=d.scenes[d.scene].nodes.map(i=>d.nodes[i]);
  assert.equal(nodes.length,scene?2:1);
  assert.ok(nodes.every(n=>!['matrix','rotation','scale','children','extensions','skin','weights'].some(k=>k in n)));
  const node=scene?nodes.find(n=>n.name==='part'):nodes[0];
  if (scene) assert.ok(nodes.some(n=>n.name==='control'));
  assert.ok(node);
  const shift=node.translation??[0,0,0];
  assert.ok(Array.isArray(shift)&&shift.length===3&&shift.every(Number.isFinite));
  const ts=[];
  for(const p of d.meshes[node.mesh].primitives) {
    assert.equal(p.mode??4,4);
    assert.ok(!p.extensions && !p.targets);
    const ps=read(p.attributes.POSITION,true), ix=read(p.indices,false);
    assert.equal(ix.length%3,0);
    assert.ok(ps.every(v=>v.every(Number.isFinite)) && ix.every(k=>k<ps.length));
    for(let i=0;i<ix.length;i+=3) ts.push(ix.slice(i,i+3).map(k=>ps[k].map((v,j)=>v+shift[j])));
  }
  return ts;
}
function checkRiser(ts,x,y0,y1) {
  // Y-up GLB: original z => Y and original y => -Z.
  const corners=[0,10].flatMap(z=>[y0,y1].map(y=>[metric(x),metric(z),-y/1000]));
  assert.equal(new Set(corners.map(p=>p.join(','))).size,4,'fixture not float32-distinguishable');
  const faces=ts.filter(t=>t.every(p=>p[0]===metric(x)));
  assert.equal(faces.length,2,'missing/extra riser triangles at x='+x);
  const ids=faces.map(t=>t.map(p=>corners.findIndex(c=>c.every((v,i)=>i===2?Math.abs(v-p[i])<=Math.min(Math.abs(y1-y0)*1e-9, 2e-12):v===p[i]))));
  assert.ok(ids.every(t=>t.every(k=>k>=0)&&new Set(t).size===3),'wrong riser coordinates at x='+x);
  assert.equal(new Set(ids.flat()).size,4,'incomplete riser corners at x='+x);
  for(const [a,b,c] of faces) {
    const nx=(b[1]-a[1])*(c[2]-a[2])-(b[2]-a[2])*(c[1]-a[1]);
    assert.ok(nx>0,'wrong riser winding or zero area at x='+x);
  }
  const zs=faces.flat().map(p=>p[2]);
  const height=Math.max(...zs)-Math.min(...zs);
  assert.ok(Math.abs(height/((y1-y0)/1000)-1)<=1e-6,'height distortion at x='+x);
  // A valid diagonal joins opposite corners; sharing an outer edge is not a quad.
  const shared=ids[0].filter(k=>ids[1].includes(k)).sort((a,b)=>a-b);
  assert.ok(JSON.stringify(shared)==='[0,3]'||JSON.stringify(shared)==='[1,2]','wrong riser diagonal at x='+x);
}
function checkShell(ts) {
  // Scope: this untransformed extrusion has 12 side quads and two 12-gon caps.
  assert.equal(ts.length,44,'unexpected triangle count');
  assert.equal(new Set(ts.flat().map(p=>p.join(','))).size,24,'vertex count');
  const edges=new Map();
  for(const tri of ts) {
    const keys=tri.map(p=>p.join(','));
    assert.equal(new Set(keys).size,3,'coincident triangle coordinates');
    const [a,b,c]=tri;
    const u=b.map((x,j)=>x-a[j]), v=c.map((x,j)=>x-a[j]);
    assert.ok(u.some((x,j)=>x*v[(j+1)%3]!==v[j]*u[(j+1)%3]),'zero area');
    for(let i=0;i<3;i++) {
      const a=keys[i],b=keys[(i+1)%3],forward=a<b;
      const edge=(forward?[a,b]:[b,a]).join('|');
      const [count,orientation]=edges.get(edge)??[0,0];
      edges.set(edge,[count+1,orientation+(forward?1:-1)]);
    }
  }
  assert.equal(edges.size,66,'unexpected edge count');
  assert.ok([...edges.values()].every(([n,o])=>n===2&&o===0),'open or inconsistently wound edge');
}
const keep=process.env.SOLIDA_PRECISION_OUT;
if(keep) mkdirSync(keep);
const work=keep || mkdtempSync(join(tmpdir(),'forma-glb-precision-'));
try {
  let failed=0;
  for(const scene of [false,true]) {
    for(const [label,h,omit] of [['thin',thin,false],['thick',thick,false],['omitted',thin,true]]) {
      const outputs={};
      for(const unit of ['mm','m']) {
        const input=source(unit,h,scene,omit);
        const paths={};
        for(const ext of ['obj','glb']) {
          const out=join(work,`${scene?'scene':'single'}-${label}-${unit}.${ext}`);
          const p=spawnSync(command,[...prefix,'eval','--strict',...(scene?['--scene']:[]),'--out',out],{input,cwd:root,encoding:'utf8',timeout:30000,maxBuffer:1024*1024});
          assert.equal(p.error,undefined);assert.equal(p.status,0,p.stderr);
          paths[ext]=out;
        }
        outputs[unit]={obj:obj(paths.obj,unit),ts:triangles(paths.glb,scene)};
      }
      equalObj(outputs.mm.obj,outputs.m.obj);
      assert.equal(outputs.mm.obj.points.length,(omit?20:24)+(scene?8:0));
      // A physically matching OBJ has every expected vertical face endpoint.
      for(let i=0;i<(omit?3:4);i++) for(const z of [0,10]) for(const y of [h[i],h[i+1]]) {
        const expected=[xs[i]/1000,y/1000,z/1000];
        assert.ok(outputs.mm.obj.points.some(p=>p.every((v,j)=>close(v,expected[j]))),'OBJ lacks expected riser endpoint');
      }
      for (const unit of ['mm','m']) {
        const ts=outputs[unit].ts;
        const caseLabel=`${scene?'scene':'single'} ${unit} ${label}`;
        if(omit) {
          // Negative control isolates the fourth riser: first must survive.
          checkRiser(ts,xs[0],h[0],h[1]);
          assert.throws(()=>checkRiser(ts,xs[3],h[3],h[4]),/missing\/extra riser triangles/);
          console.log('PASS rejected omitted riser:',caseLabel);
          continue;
        }
        const misses=[];
        xs.forEach((x,i)=>{try {checkRiser(ts,x,h[i],h[i+1]);}catch(e){misses.push(e.message)}});
        if(misses.length) {failed++; console.log('FAIL',caseLabel,misses.join('; '));}
        else { checkShell(ts); console.log('PASS all four risers and 66 paired edges:',caseLabel); }
      }
    }
  }
  assert.equal(failed,0,'GLB readback failures');
  const engine=process.argv[2]?null:await loadForma();
  const rows=[];
  for(const offset of [0,0.125,0.5,1,-1,10]) for(const scene of [false,true]) {
    const refs=[];
    for(const unit of ['mm','m']) {
      const input=source(unit,thin,scene,false,offset);
      const name=[offset,scene?'scene':'single',unit].join('_');
      const stem=join(work,name);
      writeFileSync(stem+'.forma',input);
      for(const ext of ['obj','glb']) {
        const p=spawnSync(command,[...prefix,'eval','--strict',...(scene?['--scene']:[]),'--out',stem+'.'+ext],{input,cwd:root,encoding:'utf8',timeout:30000});
        assert.equal(p.error,undefined);
        assert.equal(p.status,0,p.stderr);
      }
      const ref=obj(stem+'.obj',unit);
      refs.push(ref);
      const h=thin.map(y=>y+offset);
      for(const z of [0,10]) for(const y of h.slice(3)) {
        assert.ok(ref.points.some(p=>p.every((v,j)=>close(v,[0.04,y/1000,z/1000][j]))),'missing OBJ endpoint');
      }
      const ts=triangles(stem+'.glb',scene);
      if(engine && !scene) {
        const session=engine.createSession();
        try {
          session.insertAsset('steps.glb',readFileSync(stem+'.glb'));
          session.eval('units("'+unit+'")\npart=load("steps.glb")',{strict:true});
          const second=stem+'.roundtrip.glb';
          writeFileSync(second,session.exportBytes('glb'));
          const again=triangles(second,false);
          checkShell(again);
          for(const [i,x] of xs.entries()) checkRiser(again,x,h[i],h[i+1]);
        } finally {session.free();}
      }
      const faces=ts.filter(t=>t.every(p=>p[0]===metric(40)));
      const levels=[...new Set(ts.flat().filter(p=>p[0]===metric(40)).map(p=>-p[2]))].sort((a,b)=>a-b);
      const repeated=ts.filter(t=>new Set(t.map(p=>p.join(','))).size<3).length;
      const absoluteFloat32Levels=[...new Set(h.slice(3).map(metric))];
      const row={name,levels,absoluteFloat32Levels,repeated,faces:faces.length,triangles:ts.length,widthNm:(levels.at(-1)-levels[0])*1e9};
      rows.push(row);
      checkShell(ts);
      for(const [i,x] of xs.entries()) checkRiser(ts,x,h[i],h[i+1]);
      // Match all 24 world-space positions bijectively against the OBJ.
      // Budget float32 roundoff relative to physical feature coordinates.
      const actual=[...new Map(ts.flat().map(p=>[p.join(','),p])).values()];
      for(const [x,y,z] of ref.points.filter(p=>p[0]<0.08)) {
        const tol=[4e-9,1e-9,Math.abs(y-h[3]/1000)*1e-7+1e-17];
        const k=actual.findIndex(p=>[x,z,-y].every((v,j)=>Math.abs(v-p[j])<=tol[j]));
        assert.notEqual(k,-1,'world coordinate mismatch '+name+' '+[x,y,z]);
        actual.splice(k,1);
      }
      assert.equal(actual.length,0);
      assert.ok(Math.abs(row.widthNm/0.01-1)<=1e-6,'nominal height');
      const area=40*60-h.reduce((sum,y,i)=>sum+(y-offset)*(i===4?20:10),0);
      const volume=ts.reduce((sum,[a,b,c])=>sum+a.reduce((v,x,i)=>
        v+x*(b[(i+1)%3]*c[(i+2)%3]-b[(i+2)%3]*c[(i+1)%3]),0)/6,0);
      assert.ok(Math.abs(volume/(area*10*1e-9)-1)<5e-7,'world volume or winding');
      row.volumeM3=volume;
      row.lostRisers=0;
      row.errorPpm=(row.widthNm/0.01-1)*1e6;
      if(offset===1 && !scene && unit==='mm') {
        const alter=f=>ts.map(t=>t.map(p=>f([...p])));
        assert.throws(()=>checkShell(ts.slice(1)));
        assert.throws(()=>checkShell([...ts.slice(1),ts[1]]));
        const flip=structuredClone(ts);
        flip[0].reverse();
        assert.throws(()=>checkShell(flip));
        for(const change of [p=>[p[0],p[1],p[2]+0.001],
          p=>p[0]===metric(40)&&-p[2]===levels[1]?[p[0],p[1],-levels[0]]:p,
          p=>p[0]===metric(40)&&-p[2]===levels[1]?[p[0],p[1],p[2]-1e-13]:p]) {
          assert.throws(()=>checkRiser(alter(change),40,h[3],h[4]));
        }
      }
      console.log(JSON.stringify(row));
    }
    equalObj(...refs);
  }
  writeFileSync(join(work,'summary.json'),JSON.stringify(rows,null,2)+'\n');
} finally {if(!keep) rmSync(work,{recursive:true,force:true});}
