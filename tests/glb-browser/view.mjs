import {checkPlate} from './check.mjs';
import * as T from 'three';
import { GLTFLoader } from 'three/addons/loaders/GLTFLoader.js';
import { relativeView } from '/relative.mjs';

const renderer = new T.WebGLRenderer({antialias:false,preserveDrawingBuffer:true});
renderer.setSize(256,256);
renderer.setClearColor(0,1);
document.body.append(renderer.domElement);
const gl=renderer.getContext();
const material=new T.MeshBasicMaterial({color:0xffffff});
const loader=new GLTFLoader();
const check=(test,msg)=>{if(!test) throw new Error(msg)};

function bake(scene) {
  const result=new T.Scene();
  scene.updateMatrixWorld(true);
  scene.traverse(o=>{
    if(o.isMesh) result.add(new T.Mesh(o.geometry.clone().applyMatrix4(o.matrixWorld),material));
  });
  return result;
}

function draw(scene, camera, capture) {
  renderer.render(scene,camera);
  const pixels=new Uint8Array(256*256*4);
  gl.readPixels(0,0,256,256,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
  check(gl.getError()===gl.NO_ERROR && !gl.isContextLost(),'WebGL failure');
  const rows=[];
  for(let y=0;y<256;y++){
    let n=0;
    for(let x=0;x<256;x++) if(pixels[4*(256*y+x)]>200)n++;
    if(n>0) {
      check(n===256,'partial row');
      rows.push(y);
    }
  }
  if(capture) window.shots.push(renderer.domElement.toDataURL());
  return {height:rows.length,first:rows[0],last:rows.at(-1)};
}

window.run=async (file,offsets,save)=>{
  const {scene}=await loader.loadAsync('/'+file);
  const meshes=[];
  scene.traverse(o=>{if(o.isMesh) {
    meshes.push(o);
    o.material=material;
    check(o.geometry.index.count===132,'expected 44 triangles');
  }});
  check(meshes.length===offsets.length,'island count');
  scene.updateMatrixWorld(true);
  meshes.sort((a,b)=>b.matrixWorld.elements[14]-a.matrixWorld.elements[14]);
  const geometry=meshes.map((m,i)=>checkPlate(m,offsets[i],T));
  const original=scene.toJSON();
  const results=[];
  const flat=bake(scene);
  for(const offset of offsets){
    const z=-(offset+0.001010105)*0.001;
    const focus=new T.Vector3(0.04,0.005,z);
    const camera=new T.OrthographicCamera(-0.002,0.002,1e-11,-1e-11,0.0005,0.0015);
    camera.position.set(0.041,0.005,z);
    camera.up.set(0,0,-1);
    camera.lookAt(focus);
    const view=relativeView(scene,camera,focus);
    const local=bake(view.scene);
    const stock=draw(scene,camera,save);
    const absolute=draw(flat,camera,save);
    const relative=draw(local,view.camera,save);
    for (const t of [stock,relative]) check(t.height===128&&t.first===64&&t.last===191,JSON.stringify({file,offset,stock,absolute,relative}));
    check(absolute.height===0,'negative control unexpectedly visible');
    results.push({file,offset,geometry:geometry[results.length],stock,absolute,relative});
    local.children.forEach(o=>o.geometry.dispose());
  }
  check(JSON.stringify(original)===JSON.stringify(scene.toJSON()),'source mutation');
  for(const bad of [new T.Vector3(NaN,0,0),null]) {
    let rejected=false;
    try {relativeView(scene,new T.Camera(),bad)}catch{rejected=true}
    check(rejected,'invalid focus accepted');
  }
  meshes.forEach(o=>o.geometry.dispose());
  flat.children.forEach(o=>o.geometry.dispose());
  return results;
};
window.shots=[];
window.info={three:T.REVISION,renderer:gl.getParameter(gl.getExtension('WEBGL_debug_renderer_info').UNMASKED_RENDERER_WEBGL)};

// Inspect the actual void through the pipe and the foil's narrow side.
// A black frame cannot pass the bore test: both rims must be visible.
window.inspectFeature=async (file,feature,nested,reference)=>{
  const {scene}=await loader.loadAsync('/'+file);
  const meshes=[];
  scene.traverse(o=>{if(o.isMesh){meshes.push(o);o.material=material;}});
  const bore=feature==='bore';
  const focus=bore?new T.Vector3(.1,0,.1):new T.Vector3(-.1,.1,0);
  if(nested)focus.set(-2*(focus.x+.01),focus.y+.004,-.5*(focus.z+.003));
  const w=bore?(nested?8e-6:4e-6):.001;
  const h=bore?(nested?2e-6:4e-6):2e-6;
  const camera=new T.OrthographicCamera(-w,w,h,-h,.001,.03);
  camera.position.copy(focus).add(bore?new T.Vector3(0,.015,0):new T.Vector3(.015,0,0));
  if(bore)camera.up.set(0,0,-1);
  camera.lookAt(focus);
  const relative=relativeView(scene,camera,focus);
  function span(root,eye){
    renderer.render(root,eye);
    const pixels=new Uint8Array(256*256*4);
    gl.readPixels(0,0,256,256,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
    check(gl.getError()===gl.NO_ERROR&&!gl.isContextLost(),'WebGL failure');
    const hit=[];
    for(let i=0;i<256;i++){
      const v=pixels[4*(bore?128*256+i:i*256+128)];
      if(bore?v<32:v>224)hit.push(i);
    }
    return {pixels:hit.length,first:hit[0],last:hit.at(-1)};
  }
  const stock=span(scene,camera);
  const local=span(relative.scene,relative.camera);
  const png=renderer.domElement.toDataURL();
  meshes.forEach(o=>o.geometry.dispose());
  if(!reference){
    for(const r of [stock,local])check(Math.abs(r.pixels-128)<=1 &&
      Math.abs(r.first-64)<=1 && Math.abs(r.last-191)<=1 && r.last-r.first+1===r.pixels,
      JSON.stringify({file,feature,stock,local}));
  }
  return {file,feature,stock,local,focus:focus.toArray(),eye:camera.position.toArray(),
    ortho:[-w,w,-h,h,.001,.03],viewport:[256,256],png};
};
