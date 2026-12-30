import * as T from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';
import {relativeView,babylonInspection} from '../../lib/precision-view.mjs';

const B=window.BABYLON;
const ensure=(x,msg)=>{if(!x)throw Error(msg)};
function hardware(gl){
  const ext=gl.getExtension('WEBGL_debug_renderer_info');
  return ext?gl.getParameter(ext.UNMASKED_RENDERER_WEBGL):'unknown';
}
function mask(gl){
  const pixels=new Uint8Array(256*256*4);
  gl.readPixels(0,0,256,256,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
  ensure(!gl.isContextLost()&&gl.getError()===gl.NO_ERROR,'context');
  let count=0,wrong=0;
  for(let y=0;y<256;y++)for(let x=0;x<256;x++){
    const on=pixels[4*(y*256+x)]>200;
    count+=Number(on);
    wrong+=Number(on!==(x>=64&&x<192));
  }
  return {count,wrong};
}
function geometry(parts){
  ensure(parts.length===2,'invalid: count');
  const sets=parts.map(a=>new Set(a.map(v=>v.join(','))));
  ensure(sets.every(s=>s.size===12) && [...sets[0]].filter(p=>sets[1].has(p)).length===4,'invalid: seam');
}
const focuses=[[.01,.0025,-.001000000005],[.01,.0025,-.101000000005]];
const loader=new GLTFLoader();
const white=new T.MeshBasicMaterial({color:0xffffff});
async function three(renderer,url,shots){
  const {scene}=await loader.loadAsync(url);
  scene.updateMatrixWorld(true);
  const meshes=[];
  scene.traverse(m=>{if(m.isMesh){m.material=white;meshes.push(m)}});
  try{
    geometry(meshes.map(m=>Array.from({length:m.geometry.attributes.position.count},(_,i)=>
      new T.Vector3().fromBufferAttribute(m.geometry.attributes.position,i).applyMatrix4(m.matrixWorld).toArray())));
    return focuses.map((p,i)=>{
      const focus=new T.Vector3(...p);
      const cam=new T.OrthographicCamera(-1e-11,1e-11,.002,.002*-1,.0005,.0015);
      cam.position.copy(focus);cam.position.x+=i?-.001:.001;
      cam.rotation.y=i? -Math.PI/2 : Math.PI/2;
      const view=relativeView(scene,cam,focus);
      renderer.render(scene,cam);
      const stock=mask(renderer.getContext());
      renderer.render(view.scene,view.camera);
      const local=mask(renderer.getContext());
      if(shots)shots.push(renderer.domElement.toDataURL());
      ensure(!local.wrong,'invalid: Three pixels '+JSON.stringify({i,stock,local}));
      return {stock,local};
    });
  }finally{meshes.forEach(m=>m.geometry.dispose())}
}
async function babylon(engine,url,shots){
  const scene=new B.Scene(engine);
  try{
    scene.clearColor=new B.Color4(0,0,0,1);
    scene.useRightHandedSystem=true;
    const cam=new B.FreeCamera('eye',new B.Vector3(0,0,0),scene);
    cam.mode=B.Camera.ORTHOGRAPHIC_CAMERA;
    cam.orthoLeft=-1e-11;cam.orthoRight=1e-11;
    cam.orthoTop=.002;cam.orthoBottom=-.002;
    cam.minZ=.0005;cam.maxZ=.0015;
    const {meshes}=await B.SceneLoader.ImportMeshAsync('','',url,scene,null,'.glb');
    const parts=meshes.filter(m=>m.getTotalVertices());
    const mat=new B.StandardMaterial('unlit',scene);
    mat.disableLighting=true;mat.emissiveColor=B.Color3.White();
    geometry(parts.map(m=>{
      m.material=mat;
      const a=m.getVerticesData('position'),w=m.computeWorldMatrix(true);
      return Array.from({length:a.length/3},(_,i)=>B.Vector3.TransformCoordinates(B.Vector3.FromArray(a,i*3),w).asArray());
    }));
    await scene.whenReadyAsync();
    const inspect=babylonInspection(meshes[0],cam);
    const canvas=engine.getRenderingCanvas(),gl=canvas.getContext('webgl2');
    return focuses.map((p,i)=>{
      const focus=new B.Vector3(...p),eye=focus.add(new B.Vector3(i?-.001:.001,0,0));
      inspect.restore();cam.position.copyFrom(eye);cam.rotation.y=i?-Math.PI/2:Math.PI/2;
      scene.render();
      const stock=mask(gl);
      inspect.set(eye,focus);scene.render();
      const local=mask(gl);
      if(shots)shots.push(canvas.toDataURL());
      ensure(!local.wrong,'invalid: Babylon pixels '+JSON.stringify({i,stock,local}));
      return {stock,local};
    });
  }finally{scene.dispose()}
}
export async function experiment(inputs){
  const renderer=new T.WebGLRenderer({preserveDrawingBuffer:true,antialias:false});
  renderer.setSize(256,256);
  const canvas=document.createElement('canvas');
  canvas.width=canvas.height=256;
  const engine=new B.Engine(canvas,false,{preserveDrawingBuffer:true,useHighPrecisionMatrix:true},false);
  engine.setSize(256,256);
  const result={started:new Date().toISOString(),browser:navigator.userAgent,platform:navigator.platform,
    three:T.REVISION,babylon:B.Engine.Version,viewport:[256,256],focuses,
    renderers:[hardware(renderer.getContext()),hardware(canvas.getContext('webgl2'))],cases:[],shots:[]};
  try{
    for(const {name,url,negative} of inputs){
      const row={name,negative};
      for(const [id,fn,device] of [['three',three,renderer],['babylon',babylon,engine]]){
        try{
          row[id]=await fn(device,url,result.cases.length?null:result.shots);
        }catch(e){
          if(!negative||!e.message.includes('invalid:'))throw Error(name+' '+id+' '+e.message);
          row[id]={rejected:e.message};
        }
        ensure(!negative||row[id].rejected,'accepted '+name+' '+id);
      }
      result.cases.push(row);
    }
    return result;
  }finally{renderer.dispose();engine.dispose()}
}
window.experiment=experiment;
