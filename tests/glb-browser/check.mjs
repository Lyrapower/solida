// Independent world-space readback through the third-party loader.
export function checkPlate(mesh,offset,T) {
  const vertices=new Map(), edges=new Map();
  const points=[];
  const g=mesh.geometry;
  const require=(ok,why)=>{if(!ok)throw Error('geometry: '+why)};
  for(let i=0;i<g.index.count;i++) {
    const p=new T.Vector3().fromBufferAttribute(g.attributes.position,g.index.getX(i))
      .applyMatrix4(mesh.matrixWorld);
    const key=p.toArray().join(',');
    vertices.set(key,p);
    points.push(key);
  }
  require(vertices.size===24 && points.length===132,'count');
  let volume=0;
  for(let i=0;i<points.length;i+=3) {
    const tri=points.slice(i,i+3);
    const [a,b,c]=tri.map(k=>vertices.get(k));
    const normal=b.clone().sub(a).cross(c.clone().sub(a));
    require(normal.lengthSq()>0,'degenerate');
    volume+=a.dot(normal)/6;
    for(let j=0;j<3;j++){
      const u=tri[j],v=tri[(j+1)%3];
      const key=u+'|'+v;
      require(!edges.has(key),'repeated edge');
      edges.set(key,v+'|'+u);
    }
  }
  require(edges.size===132 && [...edges.values()].every(k=>edges.has(k)),'open');
  const levels=[0,0.001,0.00101,0.0010101,0.00101011];
  const area=2400-levels.reduce((s,h,i)=>s+h*(i===4?20:10),0);
  require(Math.abs(volume/(area*1e-8)-1)<5e-7,'volume');
  const expected=[[0,0],[0,40],[60,40],[60,levels[4]]];
  for(let i=0;i<4;i++){
    const x=(i+1)*10;
    expected.push([x,levels[i]],[x,levels[i+1]]);
    for(const z of [0,10]){
      const ys=[...vertices.values()].filter(p=>Math.abs(p.x-x/1000)<4e-9&&
        Math.abs(p.y-z/1000)<1e-9).map(p=>-p.z).sort((a,b)=>a-b);
      require(ys.length===2&&Math.abs((ys[1]-ys[0])/([1e-6,1e-8,1e-10,1e-11][i])-1)<2e-6,'rise');
    }
  }
  for(const [x,y] of expected)for(const z of [0,10]){
    const entries=[...vertices].filter(([,p])=>Math.abs(p.x-x/1000)<4e-9&&
      Math.abs(p.y-z/1000)<1e-9&&Math.abs(p.z+(offset+y)/1000)<5e-17+Math.abs(y-levels[3])*1e-10);
    require(entries.length===1,'world position');
    vertices.delete(entries[0][0]);
  }
  return {volume,edges:edges.size/2,triangles:points.length/3};
}
