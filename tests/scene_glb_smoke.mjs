// Independent readback for the static, embedded triangle GLBs in this smoke fixture.
// Not a general glTF validator. Unsupported features fail rather than count as proof.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { closeSync, constants, fstatSync, mkdtempSync, openSync, readSync, rmSync, truncateSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const multiSceneCode = `
  base = box(3, 3, 0.4, z0=0) | mat("wood", color=(0.25, 0.16, 0.10))
  steam = sphere(0.5, at=(0, 0, 1.2)) | mat("steam", color=(1, 1, 1), alpha=0.3, double_sided=true)
`;
// Model Z-up metres become GLB Y-up metres. Bounds are derived from the
// fixture, not the exporter, its metadata or its sibling implementation.
const baseBounds = [-1.5, 0, -1.5, 1.5, 0.4, 1.5];
const steamBounds = [-0.5, 0.7, -0.5, 0.5, 1.7, 0.5];
const tol = 1e-6;
const maxGlbBytes = 8*1024*1024;
const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const uint = (n) => Number.isSafeInteger(n) && n >= 0;
function at(list, i) {
  assert.ok(Array.isArray(list) && uint(i) && i < list.length, "invalid index");
  return list[i];
}
function vector(v, fallback) {
  v ??= fallback;
  assert.ok(Array.isArray(v) && v.length === fallback.length && v.every(Number.isFinite), "invalid transform");
  return v;
}
function matrix(node) {
  if (node.matrix !== undefined) {
    assert.ok(!["translation","rotation","scale"].some(k => k in node), "matrix/TRS mixed");
    const m = vector(node.matrix, identity);
    assert.deepEqual([m[3],m[7],m[11],m[15]], [0,0,0,1], "non-affine transform");
    return m;
  }
  const [x,y,z,w] = vector(node.rotation,[0,0,0,1]);
  assert.ok(Math.abs(x*x+y*y+z*z+w*w-1) < 1e-5, "nonunit quaternion");
  const [a,b,c] = vector(node.scale,[1,1,1]);
  const [p,q,r] = vector(node.translation,[0,0,0]);
  return [
    a*(1-2*y*y-2*z*z), a*(2*x*y+2*z*w), a*(2*x*z-2*y*w), 0,
    b*(2*x*y-2*z*w), b*(1-2*x*x-2*z*z), b*(2*y*z+2*x*w), 0,
    c*(2*x*z+2*y*w), c*(2*y*z-2*x*w), c*(1-2*x*x-2*y*y), 0, p,q,r,1,
  ];
}
function mul(a,b) {
  return Array.from({length:16}, (_,i) => {
    const row=i%4, col=i-row;
    return [0,1,2,3].reduce((s,k) => s+a[k*4+row]*b[col+k],0);
  });
}
function decodeGlb(b) {
  assert.ok(b.length >= 28 && b.length <= maxGlbBytes, "GLB size");
  assert.equal(b.toString("ascii",0,4), "glTF");
  assert.equal(b.readUInt32LE(4),2);
  assert.equal(b.readUInt32LE(8),b.length);
  const jn=b.readUInt32LE(12);
  assert.ok(jn%4===0 && jn+28<=b.length && b.toString("ascii",16,20)==="JSON", "JSON framing");
  const bn=b.readUInt32LE(20+jn);
  assert.ok(bn%4===0 && jn+28+bn===b.length && b.readUInt32LE(24+jn)===0x004e4942, "BIN framing");
  const d=JSON.parse(b.toString("utf8",20,20+jn));
  assert.equal(d.asset.version,"2.0");
  assert.ok(!d.extensionsRequired?.length && d.buffers?.length===1, "unsupported buffers/extensions");
  const buf=d.buffers[0], size=buf.byteLength;
  assert.ok(!("uri" in buf) && uint(size) && bn-size>=0 && bn-size<4, "invalid embedded buffer");
  return {d,bin:b.subarray(28+jn,28+jn+size)};
}
export function sceneBounds(bytes) {
  const {d,bin}=decodeGlb(bytes);
  function accessor(i, position) {
    const a=at(d.accessors,i), view=at(d.bufferViews,a.bufferView);
    assert.ok(!a.sparse && !a.extensions && !a.normalized && !view.extensions && view.buffer===0, "unsupported accessor");
    const widths={5121:1,5123:2,5125:4};
    const width=position?12:widths[a.componentType];
    assert.ok(position ? a.componentType===5126 && a.type==="VEC3" : width && a.type==="SCALAR", "unsupported accessor type");
    const off=view.byteOffset??0, len=view.byteLength, first=a.byteOffset??0, n=a.count, stride=view.byteStride??width;
    assert.ok([off,len,first,n,stride].every(uint) && n>0 && n<=100000 && stride>=width &&
      stride<=252 && off+len<=bin.length && first+(n-1)*stride+width<=len, "accessor span");
    return Array.from({length:n},(_,j) => {
      const k=off+first+j*stride;
      return position ? [bin.readFloatLE(k),bin.readFloatLE(k+4),bin.readFloatLE(k+8)] : bin.readUIntLE(k,width);
    });
  }
  const roots=at(d.scenes,d.scene).nodes??[];
  const stack=roots.map(i => [i,identity,1]), seen=new Set(), result=[];
  let work=0;
  while (stack.length) {
    const [i,parent,depth]=stack.pop(), n=at(d.nodes,i);
    assert.ok(!seen.has(i) && seen.size<256 && depth<=64, "cycle/shared node/traversal limit");
    seen.add(i);
    assert.ok(!("skin" in n) && !n.weights && !n.extensions, "unsupported node");
    const world=mul(parent,matrix(n));
    for (const child of n.children??[]) stack.push([child,world,depth+1]);
    if (!("mesh" in n)) continue;
    const mesh=at(d.meshes,n.mesh), lo=[Infinity,Infinity,Infinity], hi=[-Infinity,-Infinity,-Infinity];
    assert.ok(!mesh.weights && mesh.primitives.length>0 && mesh.primitives.length<=32, "unsupported mesh");
    for (const p of mesh.primitives) {
      assert.ok((p.mode??4)===4 && !p.extensions && !p.targets, "unsupported primitive");
      const ps=accessor(p.attributes.POSITION,true);
      const is=p.indices===undefined?ps.map((_,k)=>k):accessor(p.indices,false);
      work+=ps.length+is.length;
      assert.ok(work<=250000 && is.length%3===0, "triangle/work limit");
      for (const k of new Set(is)) {
        const v=at(ps,k);
        assert.ok(v.every(Number.isFinite), "nonfinite position");
        for(let j=0;j<3;j++) {
          const x=world[12+j]+world[j]*v[0]+world[4+j]*v[1]+world[8+j]*v[2];
          assert.ok(Number.isFinite(x), "nonfinite world position");
          lo[j]=Math.min(lo[j],x); hi[j]=Math.max(hi[j],x);
        }
      }
    }
    result.push([...lo,...hi]); // one entry per reachable mesh-bearing node, not per unique mesh
  }
  return result;
}
function matches(actual,expected) {
  const close=(a,b)=>a.every((v,i)=>Math.abs(v-b[i])<=tol);
  return actual.length===expected.length &&
    (expected.every((b,i)=>close(actual[i],b)) || [...expected].reverse().every((b,i)=>close(actual[i],b)));
}
// Read only the supplied regular file, with a hard byte cap before decoding.
function readGlbFile(path) {
  const fd=openSync(path,constants.O_RDONLY | constants.O_NONBLOCK);
  try {
    const st=fstatSync(fd);
    assert.ok(st.isFile() && st.size>=28 && st.size<=maxGlbBytes,"GLB file size/type");
    const bytes=Buffer.alloc(st.size+1);
    let n=0;
    while (n<bytes.length) {
      const got=readSync(fd,bytes,n,bytes.length-n,null);
      if (!got) break;
      n+=got;
    }
    assert.equal(n,st.size,"GLB file size changed during read");
    return bytes.subarray(0,n);
  } finally {
    closeSync(fd);
  }
}
function checkDemoGlb(path) {
  const bounds=sceneBounds(readGlbFile(path));
  assert.ok(matches(bounds,[baseBounds,steamBounds]),"Expected both demo parts: "+JSON.stringify(bounds));
  console.log("PASS demo GLB: two active parts with expected bounds",JSON.stringify(bounds));
}

export function runSceneGlbSmoke(command,args=[]) {
  const tmp=mkdtempSync(join(tmpdir(),"forma-scene-glb-"));
  try {
    const run=(name,flags,input=multiSceneCode)=>{
      const path=join(tmp,name);
      const proc=spawnSync(command,[...args,"eval","--strict",...flags,"--out",path],{
        input,encoding:"utf8",timeout:30000,maxBuffer:1024*1024,
      });
      assert.ifError(proc.error);
      assert.equal(proc.status,0,proc.stderr);
      const bytes=readGlbFile(path);
      return {bytes,bounds:sceneBounds(bytes),stderr:proc.stderr};
    };
    const whole=run("scene.glb",["--scene"]);
    assert.ok(matches(whole.bounds,[baseBounds,steamBounds]), JSON.stringify(whole.bounds));
    // Keep the original mesh table and BIN but remove one active root.
    // This mutation catches a checker that counts global meshes, not the scene.
    const {d,bin}=decodeGlb(whole.bytes);
    const scene=at(d.scenes,d.scene);
    assert.equal(scene.nodes.length,2,"fixture expects two roots");
    scene.nodes=scene.nodes.slice(0,1);
    const json=Buffer.from(JSON.stringify(d));
    const jp=Buffer.concat([json,Buffer.alloc((4-json.length%4)%4,0x20)]);
    const bp=Buffer.concat([bin,Buffer.alloc((4-bin.length%4)%4)]);
    const header=Buffer.alloc(20);
    header.write("glTF",0); header.writeUInt32LE(2,4);
    header.writeUInt32LE(28+jp.length+bp.length,8);
    header.writeUInt32LE(jp.length,12); header.write("JSON",16);
    const bh=Buffer.alloc(8);
    bh.writeUInt32LE(bp.length,0); bh.writeUInt32LE(0x004e4942,4);
    const inactive=sceneBounds(Buffer.concat([header,jp,bh,bp]));
    assert.equal(inactive.length,1);
    assert.ok(!matches(inactive,[baseBounds,steamBounds]),"inactive mesh must not count");
    const last=run("no-scene.glb",[]);
    assert.ok(last.stderr.includes("--scene"),last.stderr);
    assert.ok(matches(last.bounds,[steamBounds]),JSON.stringify(last.bounds));
    assert.ok(!matches(last.bounds,[baseBounds,steamBounds]),"last-part export must fail the full-scene contract");
    // Exercise the actual visitor command on the unstyled README fixture.
    // Overwrite the same path with a successful (but incomplete) CLI export.
    const demoCode="base = box(3, 3, 0.4, z0=0)\nsteam = sphere(0.5, at=(0, 0, 1.2))\n";
    const demoPath=join(tmp,"visitor.glb");
    const check=(path,pass)=>{
      const proc=spawnSync(process.execPath,[fileURLToPath(import.meta.url),"--check-demo-glb",path],{
        encoding:"utf8",timeout:30000,maxBuffer:1024*1024,
      });
      assert.ifError(proc.error);
      assert.equal(proc.signal,null);
      assert.equal(proc.status,pass?0:1,proc.stdout+proc.stderr);
      assert.equal(proc.stdout.includes("PASS demo GLB:"),pass);
    };
    run("visitor.glb",["--scene"],demoCode);
    check(demoPath,true);
    run("visitor.glb",[],demoCode);
    check(demoPath,false);
    writeFileSync(demoPath,Buffer.alloc(28));
    check(demoPath,false);
    truncateSync(demoPath,maxGlbBytes+1);
    check(demoPath,false);
    rmSync(demoPath);
    check(demoPath,false);
    console.log("PASS visitor GLB: exact path accepted; same-path last-part, malformed, oversized and missing files rejected");
    console.log("PASS GLB: two active parts with expected bounds; last-part and inactive-root controls rejected as scenes",JSON.stringify({scene:whole.bounds,last:last.bounds}));
  } finally {
    rmSync(tmp,{recursive:true,force:true});
  }
}
if (process.argv[1] && resolve(process.argv[1])===fileURLToPath(import.meta.url)) {
  const native=process.argv[2];
  const usage="usage: node tests/scene_glb_smoke.mjs [native-binary | --check-demo-glb FILE]";
  if (native==="--check-demo-glb") {
    assert.ok(process.argv.length===4 && process.argv[3],usage);
    checkDemoGlb(process.argv[3]);
  } else {
    assert.ok(process.argv.length<=3,usage);
    runSceneGlbSmoke(native?resolve(native):process.execPath,native?[]:[fileURLToPath(new URL("../bin/forma.mjs",import.meta.url))]);
  }
}
