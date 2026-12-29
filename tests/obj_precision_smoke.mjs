// External CC0 staircase reconstruction: raykholo/models PR #21,
// pinned 11eb06a0c2949cb9c6cfb747f027540801faed62. Not STEP import.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const command = process.argv[2] ? resolve(process.argv[2]) : process.execPath;
const prefix = process.argv[2] ? [] : [join(root, 'bin/forma.mjs')];
const input = 'units("mm")\npart = extrude2d([(0,0),(10,0),(10,0.001),(20,0.001),(20,0.00101),(30,0.00101),(30,0.0010101),(40,0.0010101),(40,0.00101011),(60,0.00101011),(60,40),(0,40)], 0, 10)\n';
const expected = new Map([[10,[0,0.001]],[20,[0.001,0.00101]],[30,[0.00101,0.0010101]],[40,[0.0010101,0.00101011]]]);
const work = mkdtempSync(join(tmpdir(), 'forma-obj-precision-'));
try {
  for (const scene of [false, true]) {
    const path = join(work, scene ? 'scene.obj' : 'part.obj');
    const run = spawnSync(command, [...prefix,'eval','--strict',...(scene?['--scene']:[]),'--out',path], {
      cwd: root, input: input+(scene?'control = box(1,1,1,at=(100,100,100))\n':''), encoding: 'utf8',
      timeout: 30000, maxBuffer: 1024*1024
    });
    assert.equal(run.error, undefined);
    assert.equal(run.status, 0, run.stderr);
    const text = readFileSync(path,'utf8');
    const all = text.split(/\r?\n/).filter(l=>l.startsWith('v ')).map(l=>l.trim().split(/\s+/).slice(1).map(Number));
    assert.equal(all.length, scene?32:24);
    assert.ok(all.every(v=>v.length===3 && v.every(Number.isFinite)));
    for (const [x,values] of expected) {
      for (const z of [0,10]) {
        const actual = [...new Set(all.filter(v=>v[0]===x && v[2]===z).map(v=>v[1]))].sort((a,b)=>a-b);
        assert.deepEqual(actual, values, `${scene?'scene':'single'} OBJ step at x=${x}, z=${z}`);
      }
    }
    assert.equal(new Set(all.map(v=>v.join(','))).size, all.length,'coincident serialized vertices');
    console.log(`PASS: ${scene?'scene':'single'} OBJ retained all 4 step coordinates`);
  }
} finally {
  rmSync(work,{recursive:true,force:true});
}
