import {chromium} from 'playwright-core';
import {readFileSync,writeFileSync,mkdirSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {createServer} from 'node:http';
import {fileURLToPath} from 'node:url';
import {resolve,join} from 'node:path';
import assert from 'node:assert/strict';
const here=fileURLToPath(new URL('.',import.meta.url));
const out=resolve(process.argv[2]);
mkdirSync(out);
const files=new Map();
const runs=[];
const connected=[];
const probes=[], invalidFeatures=[];
for(const [runtime,command,args] of [
  ['node',process.execPath,[join(here,'../../bin/forma.mjs')]],
  ['native',resolve(process.argv[3]),[]],
]){
  const folder=join(out,runtime+'-matrix');
  const matrix=spawnSync('python3',[join(here,'../glb_matrix.py'),folder,command,...args],
    {encoding:'utf8',timeout:90000});
  assert.equal(matrix.status,0,matrix.stdout+matrix.stderr);
  for(const name of ['connected-mm-1-single','connected-m-1-scene','slanted-mm-1-single','slanted-m-1-scene','crack','missing','scale','collapse','stretch']){
    const file=runtime+'-'+name+'.glb';
    files.set('/'+file,join(folder,name+'.glb'));
    connected.push({name:file,url:'/'+file,negative:!/^(connected|slanted)-/.test(name)});
  }
  for(const [mutation,feature] of [['blocked','bore'],['missing','foil']]){
    const file=runtime+'-'+mutation+'.glb';
    files.set('/'+file,join(folder,'mixed-mm.'+mutation+'.glb'));
    invalidFeatures.push([file,feature,true,false]);
  }
  for(const unit of ['mm','m'])for(const suffix of ['','.nested']){
    const file=runtime+'-mixed-'+unit+suffix+'.glb';
    files.set('/'+file,join(folder,'mixed-'+unit+suffix+'.glb'));
    for(const feature of ['bore','foil'])probes.push([file,feature,!!suffix,false]);
  }
  for(const feature of ['bore','foil']){
    const file=runtime+'-'+feature+'.glb';
    files.set('/'+file,join(folder,feature+'-mm.glb'));
    probes.push([file,feature,false,false]);
  }
  for(const scene of [false,true]) for(const units of ['mm','m']){
    const offsets=[1,101];
    const u=x=>Number((x*(units==='mm'?1:0.001)).toPrecision(15));
    const points=[[0,1],[10,1],[10,1.001],[20,1.001],[20,1.00101],[30,1.00101],
      [30,1.0010101],[40,1.0010101],[40,1.00101011],[60,1.00101011],[60,41],[0,41]];
    const input='units("'+units+'")\npart = extrude2d(['+points.map(p=>'('+p.map(u)+')').join(',')+
      '],0,'+u(10)+') | array(2, (0,'+u(100)+',0), false)\n';
    const stem=[runtime,scene?'scene':'single',units].join('-');
    const file=stem+'.glb';
    const path=join(out,file);
    writeFileSync(join(out,stem+'.forma'),input);
    const result=spawnSync(command,[...args,'eval','--strict',...(scene?['--scene']:[]),'--out',path],
      {input,encoding:'utf8',timeout:30000});
    assert.equal(result.status,0,result.stderr);
    files.set('/'+file,path);
    runs.push({file,offsets});
  }
}
// Optional comparison with separately audited package outputs.
if(process.argv[4])for(const feature of ['bore','foil']){
  const file='reference-'+feature+'.glb';
  files.set('/'+file,resolve(process.argv[4],feature+'-mm.glb'));
  probes.push([file,feature,false,true]);
}
// Mutate actual GLB bytes without using the loader or exporter.
const controls=[];
for(const name of ['shift','collapse','stretch','flip']){
  const src=readFileSync(join(out,runs[0].file));
  const size=src.readUInt32LE(12);
  const gltf=JSON.parse(src.toString('utf8',20,20+size));
  const n=gltf.nodes[0],prim=gltf.meshes[n.mesh].primitives[0];
  const accessor=gltf.accessors[name==='flip'?prim.indices:prim.attributes.POSITION];
  const start=28+size+(gltf.bufferViews[accessor.bufferView].byteOffset??0)+(accessor.byteOffset??0);
  if(name==='shift') n.translation[2]*=-1;
  else if(name==='flip') {
    const w=accessor.componentType===5123?2:4;
    const a=src.readUIntLE(start,w);
    src.writeUIntLE(src.readUIntLE(start+w,w),start,w);
    src.writeUIntLE(a,start+w,w);
  } else {
    let changed=0;
    for(let i=0;i<accessor.count;i++) {
      const at=start+i*12+8,z=src.readFloatLE(at);
      if(Math.abs(z+1e-11)<1e-17){src.writeFloatLE(name==='collapse'?0:z*1.25,at);changed++;}
    }
    assert(changed>0);
    accessor.min[2]=Math.min(...Array.from({length:accessor.count},(_,i)=>src.readFloatLE(start+i*12+8)));
  }
  const json=Buffer.from(JSON.stringify(gltf));
  const header=Buffer.from(src.subarray(0,20));
  const padded=Buffer.alloc(Math.ceil(json.length/4)*4,32);
  json.copy(padded);
  header.writeUInt32LE(src.length+padded.length-size,8);
  header.writeUInt32LE(padded.length,12);
  const path=join(out,name+'.glb');
  writeFileSync(path,Buffer.concat([header,padded,src.subarray(20+size)]));
  files.set('/'+name+'.glb',path);
  controls.push(name+'.glb');
}
files.set('/check.mjs',join(here,'check.mjs'));
const three=join(here,'node_modules/three');
for(const [url,path] of [['/three.js',join(three,'build/three.module.js')],
  ['/addons/loaders/GLTFLoader.js',join(three,'examples/jsm/loaders/GLTFLoader.js')],
  ['/addons/utils/BufferGeometryUtils.js',join(three,'examples/jsm/utils/BufferGeometryUtils.js')],
  ['/relative.mjs',join(here,'../../lib/precision-view.mjs')],['/view.mjs',join(here,'view.mjs')]]) files.set(url,path);
for(const [url,path] of [['/b.js','node_modules/babylonjs/babylon.js'],['/l.js','node_modules/babylonjs-loaders/babylon.glTF2FileLoader.min.js'],['/babylon.mjs','babylon.mjs']]) files.set(url,join(here,path));
files.set('/lib/precision-view.mjs',join(here,'../../lib/precision-view.mjs'));
files.set('/connected.mjs',join(here,'connected.mjs'));
const server=createServer((req,res)=>{
  if(req.url==='/connected') return res.end('<!doctype html><script src="/b.js"></script><script src="/l.js"></script><script type="importmap">{"imports":{"three":"/three.js","three/addons/":"/addons/"}}</script><script type="module" src="/connected.mjs"></script>');
  if(req.url==='/babylon') return res.end('<!doctype html><script src="/b.js"></script><script src="/l.js"></script><script type="module" src="/babylon.mjs"></script>');
  if(req.url==='/') return res.end('<!doctype html><script type="importmap">{"imports":{"three":"/three.js","three/addons/":"/addons/"}}</script><script type="module" src="/view.mjs"></script>');
  if(!files.has(req.url))return res.writeHead(404).end();
  res.setHeader('Content-Type',req.url.endsWith('.glb')?'model/gltf-binary':'text/javascript');
  res.end(readFileSync(files.get(req.url)));
});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
let browser;
try{
  const executablePath=process.env.GLB_CHROME;
  if(executablePath) {
    browser=await chromium.launch({executablePath,headless:process.env.GLB_HEADED!=='1'});
  } else {
    const {default:chrome}=await import('@sparticuz/chromium');
    browser=await chromium.launch({executablePath:await chrome.executablePath(),args:chrome.args});
  }
  const page=await browser.newPage();
  page.on('pageerror',e=>console.error(e));
  page.on('console',msg=>{if(msg.type()==='error') console.error(msg.text())});
  await page.goto('http://127.0.0.1:'+server.address().port+'/');
  await page.waitForFunction(()=>!!window.info,null,{timeout:12000});
  const report={browser:browser.version(),...await page.evaluate(()=>window.info),results:[]};
  report.launch=executablePath?'system':'bundled';
  console.log(report);
  if(process.env.GLB_REJECT_SOFTWARE==='1'){
    assert(report.renderer&&!/swiftshader|llvmpipe|lavapipe|software|basic render|softpipe/i.test(report.renderer),
      'Software or unidentified renderer rejected');
  }
  for(const {file,offsets} of runs) {
    const rows=await page.evaluate(a=>window.run(...a),[file,offsets,file===runs[0].file]);
    report.results.push(...rows);
    console.log(file,rows.map(r=>[r.offset,r.stock.height,r.absolute.height,r.relative.height]));
  }
  report.rejected=[];
  for(const file of controls){
    await assert.rejects(page.evaluate(f=>window.run(f,[1,101],false),file),/geometry:/);
    report.rejected.push(file);
  }
  report.features=[];
  for(const args of probes){
    const {png,...measurement}=await page.evaluate(a=>window.inspectFeature(...a),args);
    report.features.push(measurement);
    writeFileSync(join(out,measurement.file+'-'+measurement.feature+'.png'),Buffer.from(png.split(',')[1],'base64'));
  }
  report.featureRejections=[];
  for(const args of invalidFeatures){
    await assert.rejects(page.evaluate(a=>window.inspectFeature(...a),args),/"pixels":/);
    report.featureRejections.push(args[0]);
  }
  console.log('Feature probes',report.features.length);
  const shots=await page.evaluate(()=>window.shots);
  assert.equal(shots.length,6);
  shots.forEach((s,i)=>writeFileSync(join(out,['near','far'][Math.floor(i/3)]+'-'+['stock','absolute','relative'][i%3]+'.png'),Buffer.from(s.split(',')[1],'base64')));
  await page.goto('http://127.0.0.1:'+server.address().port+'/babylon');
  await page.waitForFunction(()=>!!window.babylonVersion,null,{timeout:12000});
  report.babylon=await page.evaluate(()=>window.babylonVersion);
  report.babylonResults=[];
  for(const {file,offsets} of runs) {
    const rows=await page.evaluate(a=>window.babylonRun(...a),[file,offsets,file===runs[0].file]);
    report.babylonResults.push({file,rows});
    console.log(file,rows.map(r=>[r.offset,r.world.width,r.relative.width]));
  }
  const babylonShots=await page.evaluate(()=>window.babylonShots);
  assert.equal(babylonShots.length,4);
  babylonShots.forEach((s,i)=>writeFileSync(join(out,'babylon-'+['near','far'][Math.floor(i/2)]+'-'+['world','relative'][i%2]+'.png'),Buffer.from(s.split(',')[1],'base64')));
  report.pixelRejections=[];
  for(const file of ['shift.glb','collapse.glb','stretch.glb']){
    await assert.rejects(page.evaluate(f=>window.babylonRun(f,[1,101],false),file),/coverage:/);
    report.pixelRejections.push(file);
  }
  await page.goto('http://127.0.0.1:'+server.address().port+'/connected');
  await page.waitForFunction(()=>!!window.experiment,null,{timeout:12000});
  report.connected=await page.evaluate(async inputs=>{
    for(const input of inputs)input.url=new URL(input.url,location.href).href;
    return window.experiment(inputs);
  },connected);
  console.log('Connected probes',report.connected.cases.length);
  writeFileSync(join(out,'report.json'),JSON.stringify(report,null,2));
}finally{await browser?.close();server.close();}
