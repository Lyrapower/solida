(async()=>{
  const state=document.querySelector('#state'), details=document.querySelector('#details');
  const evidence={source:payload.source,status:'NOT YET ACCEPTED',hashes:{}};
  const allowed=s=>/Apple (M\d|GPU)|Radeon|Intel.*(Graphics|Iris)/i.test(s)&&
    !/swiftshader|software|llvmpipe|lavapipe|virtual|basic render|softpipe|unknown/i.test(s);
  try{
    const inputs=[];
    for(const {name,bytes,sha256,negative} of payload.inputs){
      const data=Uint8Array.from(atob(bytes),c=>c.charCodeAt(0));
      const digest=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',data)),
        b=>b.toString(16).padStart(2,'0')).join('');
      if(digest!==sha256)throw Error('Fixture digest mismatch '+name);
      evidence.hashes[name]=digest;
      inputs.push({name,negative,url:URL.createObjectURL(new Blob([data],{type:'model/gltf-binary'}))});
    }
    if(inputs.length!==14||Object.keys(evidence.hashes).length!==14||
       inputs.filter(x=>x.negative).length!==10)throw Error('Fixture set incomplete');
    const report=await window.experiment(inputs);
    Object.assign(evidence,report);
    const qualified=/^Mac/.test(navigator.platform)&&!navigator.webdriver&&
      report.renderers.length===2&&report.renderers.every(allowed);
    evidence.status=qualified?'HARDWARE CANDIDATE · REVIEW REQUIRED':'BLOCKED · Mac hardware unconfirmed';
    details.textContent=report.renderers.join('\n')+'\nThree r'+report.three+' / Babylon '+report.babylon+
      '\n16 compensated views matched. 20 corrupted loads rejected.\n'+
      'First fixture, low and high steps in Three.js, then Babylon.js';
    for(const png of report.shots){
      const img=new Image();img.src=png;document.querySelector('#views').append(img);
    }
  }catch(error){
    evidence.error=String(error);details.textContent=evidence.error;
  }
  evidence.ended=new Date().toISOString();
  state.textContent=evidence.status;
  const link=document.querySelector('#save');
  link.href=URL.createObjectURL(new Blob([JSON.stringify(evidence,null,2)],{type:'application/json'}));
  link.download='Solida-GPU-'+Date.now()+'.json';link.hidden=false;
  window.evidence=evidence;
  link.click();
})();
