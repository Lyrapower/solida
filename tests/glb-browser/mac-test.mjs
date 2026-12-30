import {chromium} from 'playwright-core';
import chrome from '@sparticuz/chromium';
import {pathToFileURL} from 'node:url';
import {readFileSync,writeFileSync,mkdtempSync} from 'node:fs';
import {join} from 'node:path';
import {tmpdir} from 'node:os';
import assert from 'node:assert/strict';
const scratch=mkdtempSync(join(tmpdir(),'offline-'));
const browser=await chromium.launch({executablePath:await chrome.executablePath(),args:chrome.args});
try{
  for(const tamper of [false,true]){
    const page=await browser.newPage({offline:true});
    page.on('pageerror',e=>console.error(e.message.slice(0,200)));
    page.on('console',m=>{if(m.type()==='error')console.error(m.text().slice(0,200))});
    let file=process.argv[2];
    if(tamper){
      const html=readFileSync(file,'utf8').replace(/"sha256": "[a-f0-9]/,'"sha256": "X');
      file=join(scratch,'tampered.html');
      writeFileSync(file,html);
    }
    const saved=page.waitForEvent('download',{timeout:60000});
    await page.goto(pathToFileURL(file).href);
    const path=await (await saved).path();
    const report=JSON.parse(readFileSync(path));
    console.log(report.status,report.error,report.renderers);
    if(tamper)assert.match(report.error,/digest mismatch/);
    else{
      assert.match(report.status,/BLOCKED/);
      assert.equal(report.cases.length,14);
      assert.equal(report.shots.length,4);
      assert(report.renderers.every(x=>/SwiftShader/i.test(x)));
      writeFileSync(process.argv[3],JSON.stringify(report,null,2));
    }
    await page.close();
  }
}finally{await browser.close()}
