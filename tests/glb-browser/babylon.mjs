import {babylonInspection} from '/relative.mjs';
const B=window.BABYLON;
const canvas=document.createElement('canvas');
canvas.width=canvas.height=256;
document.body.append(canvas);
const engine=new B.Engine(canvas,false,{preserveDrawingBuffer:true,useHighPrecisionMatrix:true},false);
engine.setSize(256,256);
const gl=canvas.getContext('webgl2');
const assert=(ok,msg)=>{if(!ok)throw Error(msg)};

window.babylonShots=[];
window.babylonRun=async (file,offsets,save)=>{
  const scene=new B.Scene(engine);
  try {
  scene.clearColor=new B.Color4(0,0,0,1);
  scene.useRightHandedSystem=true;
  const cam=new B.FreeCamera('eye',new B.Vector3(0.001,0,0),scene);
  cam.mode=B.Camera.ORTHOGRAPHIC_CAMERA;
  cam.orthoLeft=-1e-11;cam.orthoRight=1e-11;
  cam.orthoTop=0.002;cam.orthoBottom=-0.002;
  cam.minZ=0.0005;cam.maxZ=0.0015;
  const {meshes}=await B.SceneLoader.ImportMeshAsync('', '/', file,scene);
  const mat=new B.StandardMaterial('unlit',scene);
  mat.disableLighting=true;mat.emissiveColor=B.Color3.White();
  const parts=meshes.filter(m=>m.getTotalVertices());
  assert(parts.length===offsets.length,'Babylon mesh count');
  for(const m of parts){assert(m.getTotalIndices()===132,'Babylon topology');m.material=mat;}
  const root=meshes[0];
  const base=root.position.clone();
  const inspection=babylonInspection(root,cam);
  let rejected=false;
  try {inspection.set(cam.position,new B.Vector3(0,NaN,0))} catch {rejected=true}
  assert(rejected,'invalid focus accepted');
  await scene.whenReadyAsync();
  const rows=[];
  for(const offset of offsets) {
    const focus=new B.Vector3(0.04,0.005,-(offset+0.001010105)*0.001);
    const row={offset};
    for(const relative of [false,true]) {
      const eye=focus.add(new B.Vector3(0.001,0,0));
      if(relative) inspection.set(eye,focus);
      else {inspection.restore();cam.position.copyFrom(eye);}
      cam.rotation.y=Math.PI/2;
      scene.render();
      const pixels=new Uint8Array(256*256*4);
      gl.readPixels(0,0,256,256,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
      assert(gl.getError()===gl.NO_ERROR&&!gl.isContextLost(),'Babylon WebGL failure');
      if(save) window.babylonShots.push(canvas.toDataURL());
      const hits=[];
      for(let y=0;y<256;y++) {
        let count=0;
        for(let x=0;x<256;x++) if(pixels[4*(x*256+y)]>200)count++;
        if(count) hits.push([y,count]);
      }
      row[relative?'relative':'world']={width:hits.length,first:hits[0],last:hits.at(-1),pixels:hits.reduce((a,b)=>a+b[1],0)};
    }
    assert(row.relative.width===128 && row.relative.pixels===32768 &&
      row.relative.first[0]===64 && row.relative.last[0]===191,'coverage: '+JSON.stringify(row));
    rows.push(row);
  }
  inspection.restore();
  assert(root.position.equals(base),'root transform not restored');
  return rows;
  } finally {scene.dispose();}
};
window.babylonVersion=B.Engine.Version;
