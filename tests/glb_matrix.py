"""Independent static GLB readback. No project imports. Python 3.10+."""
import argparse
from collections import Counter
from copy import deepcopy
from hashlib import sha256
from itertools import product
import json
import math
from pathlib import Path
import struct
import subprocess

if not __debug__:
    raise SystemExit("Validation requires assertions")
PPM = 1e-6
HEIGHTS = (0, .001, .00101, .0010101, .00101011)
PROFILE = [(0, 0)] + [(10*(i+1), h) for i in range(4) for h in HEIGHTS[i:i+2]]
PROFILE += [(60, HEIGHTS[-1]), (60, 40), (0, 40)]


def fixtures():
    for unit in ('mm', 'm'):
        def f(mm):
            return format(mm if unit == 'mm' else mm/1000, '.15g')

        def plate(offset):
            polygon = ','.join(f'({f(x)},{f(y+offset)})' for x,y in PROFILE)
            return f'plate = extrude2d([{polygon}],0,{f(10)})'

        prefix = f'units("{unit}")\n'
        bore = f'bore = pipe({f(3)},{f(.002)},{f(4)},segs=16,at=({f(100)},{f(-100)},0))'
        foil = f'foil = box({f(8)},{f(5)},{f(.002)},at=({f(-100)},0,{f(100)}))'
        array = plate(1)+f' | array(2, (0,{f(100)},0), false)'
        for name, text, expected in [('origin',plate(0),[0]), ('negative',plate(-1),[-1]),
                ('array',array,[1,101]), ('bore',bore,['bore']), ('foil',foil,['foil'])]:
            yield name+'-'+unit, prefix+text+'\n', False, expected
        mixed = ''.join(s+' | group("rig/head")\n' for s in (array,bore,foil))
        yield 'mixed-'+unit, prefix+mixed, True, [1,101,'bore','foil']


def unpack(b):
    assert struct.unpack_from('<4sII',b)==(b'glTF',2,len(b))
    size, typ = struct.unpack_from('<I4s',b,12)
    assert typ == b'JSON' and size%4==0
    assert struct.unpack_from('<I4s',b,20+size)==(len(b)-28-size,b'BIN\0')
    return json.loads(b[20:20+size]), b[28+size:]


def transform(node,p):
    assert not ({'matrix','extensions','skin','weights'} & node.keys())
    a,b,c = (v*s for v,s in zip(p,node.get('scale',[1]*3),strict=True))
    x,y,z,w = node.get('rotation',[0,0,0,1])
    assert abs(x*x+y*y+z*z+w*w-1)<1e-10
    i,j,k = 2*(y*c-z*b),2*(z*a-x*c),2*(x*b-y*a)
    rotated = (a+w*i+y*k-z*j,b+w*j+z*i-x*k,c+w*k+x*j-y*i)
    return tuple(v+t for v,t in zip(rotated,node.get('translation',[0]*3),strict=True))


def decode(doc, binary):
    assert not doc.get('extensionsRequired') and len(doc['buffers'])==1
    assert doc['buffers'][0].get('uri') is None
    def get(seq,index):
        assert type(index) is int and 0<=index<len(seq)
        return seq[index]

    def read(index,position):
        a=get(doc['accessors'],index)
        v=get(doc['bufferViews'],a['bufferView'])
        assert v['buffer']==0 and not v.get('byteStride') and not a.get('sparse') and not a.get('normalized')
        assert a['type']==('VEC3' if position else 'SCALAR')
        fmt=({5126:'<fff'} if position else {5123:'<H',5125:'<I'})[a['componentType']]
        size=struct.calcsize(fmt)
        base,off,n=v.get('byteOffset',0),a.get('byteOffset',0),a['count']
        assert min(base,off)>=0 and n>0 and off+n*size<=v['byteLength']
        assert base+v['byteLength']<=doc['buffers'][0]['byteLength']<=len(binary)
        vals=list(struct.iter_unpack(fmt,binary[base+off:base+off+n*size]))
        if position:
            assert all(math.isfinite(x) for row in vals for x in row)
            for key,op in [('min',min),('max',max)]:
                for x,y in zip(a[key],map(op,zip(*vals)),strict=True):
                    assert struct.pack('<f',x)==struct.pack('<f',y) or x==y
        return vals

    seen=set()
    result=[]
    def visit(idx,parents):
        assert idx not in seen and len(parents)<64, 'cycle or repeated child'
        node=get(doc['nodes'],idx)
        seen.add(idx)
        chain=[node]+parents
        if 'mesh' in node:
            triangles=[]
            for p in get(doc['meshes'],node['mesh'])['primitives']:
                assert p.get('mode',4)==4 and not p.get('targets') and not p.get('extensions')
                verts=[]
                for vertex in read(p['attributes']['POSITION'],True):
                    for n in chain:
                        vertex=transform(n,vertex)
                    x,y,z=vertex
                    verts.append((x,-z,y))
                pts=[get(verts,i) for i, in read(p['indices'],False)]
                assert len(pts)%3==0
                triangles.extend(zip(*[iter(pts)]*3))
            result.append((node.get('name'),triangles))
        for child in node.get('children',[]):
            visit(child,chain)
    for idx in get(doc['scenes'],doc['scene'])['nodes']:
        visit(idx,[])
    return result


def analytic(kind):
    if kind=='foil':
        return list(product((-.104,-.096),(-.0025,.0025),(.099999,.100001))), 8e-3*5e-3*2e-6,12
    if kind=='bore':
        pts=[(.1+r*math.cos(math.tau*i/16),-.1+r*math.sin(math.tau*i/16),z)
             for r,i,z in product((.003,2e-6),range(16),(-.002,.002))]
        return pts,8*math.sin(math.tau/16)*(.003**2-(2e-6)**2)*.004,128
    area=2400-sum(h*w for h,w in zip(HEIGHTS,[10,10,10,10,20]))
    return [(x/1000,(kind+y)/1000,z) for x,y in PROFILE for z in (0,.01)],area*1e-8,44


def measure(tris,kind,nested):
    expected,vol,count=analytic(kind)
    # Controlled parent fixture: inner translation in glTF, then an outer
    # 180-degree Y rotation and scale (2, 1, 0.5), independently expanded.
    if nested:
        expected=[(-2*(x+.01),-.5*(y-.003),z+.004) for x,y,z in expected]
    pts=set(p for t in tris for p in t)
    assert len(pts)==len(expected) and len(tris)==count,'geometry count'
    edges=Counter((a,b) for t in tris for a,b in zip(t,t[1:]+t[:1]))
    assert all(a!=b and n==edges[b,a]==1 for (a,b),n in edges.items()),'open or reversed'
    assert len(pts)-len(edges)//2+count==(0 if kind=='bore' else 2),'Euler'
    reached={next(iter(pts))}
    while True:
        new={b for a,b in edges if a in reached}-reached
        if not new: break
        reached.update(new)
    assert reached==pts,'connectivity'
    terms=[]
    anchor=next(iter(pts))
    for tri in tris:
        a,b,c=([v-u for v,u in zip(p,anchor)] for p in tri)
        ab,ac=([x-y for x,y in zip(p,a)] for p in (b,c))
        cross=[ab[i]*ac[j]-ab[j]*ac[i] for i,j in ((1,2),(2,0),(0,1))]
        assert math.hypot(*cross)>0,'zero area'
        terms.append(sum(x*y for x,y in zip(a,cross))/6)
    metrics={}
    def record(key,observed,nominal,budget=PPM):
        delta=abs(observed-nominal)
        relative=delta/abs(nominal)
        metrics[key]=dict(value=observed,expected=nominal,absolute=delta,relative=relative)
        assert relative<=budget,(key,relative)
    record('volume_m3',math.fsum(terms),vol,3*PPM)
    bounds=lambda cloud:[[min(axis),max(axis)] for axis in zip(*cloud)]
    box,ideal=bounds(pts),bounds(expected)
    sizes=[hi-lo for lo,hi in ideal]
    for i,(lo,hi) in enumerate(box):
        record('xyz'[i]+'_extent_m',hi-lo,sizes[i])
    remaining=pts.copy()
    actual=[]
    for p in expected:
        best=min(remaining,key=lambda q:math.dist(p,q))
        assert all(abs(x-y)<=s*PPM+4*math.ulp(x) for x,y,s in zip(p,best,sizes)),'position'
        remaining.remove(best)
        actual.append(best)
    if kind=='bore':
        # The through-axis must miss every triangle, including both caps.
        cx,cy=(-.22,.0515) if nested else (.1,-.1)
        for t in tris:
            signs=[(a[0]-cx)*(b[1]-cy)-(a[1]-cy)*(b[0]-cx) for a,b in zip(t,t[1:]+t[:1])]
            assert min(signs)<0<max(signs),'blocked through-axis'
        for i,(x,y,_) in enumerate(actual[32:]):
            record(f'bore_radius_{i}_m',math.hypot((x-cx)/(2 if nested else 1),
                   (y-cy)/(.5 if nested else 1)),2e-6)
    elif kind!='foil':
        for i in range(4):
            for depth in range(2):
                j=2+i*4+depth
                record(f'level_{i+1}_{depth}_m',abs(actual[j+2][1]-actual[depth][1]),
                       HEIGHTS[i+1]*.001*(.5 if nested else 1))
                record(f'rise_{i+1}_{depth}_m',abs(actual[j+2][1]-actual[j][1]),
                       [1e-6,1e-8,1e-10,1e-11][i]*(.5 if nested else 1))
    return dict(kind=kind,vertices=len(pts),edges=len(edges)//2,triangles=count,bounds_m=box,
                expected_bounds_m=ideal,max_world_error_m=max(map(math.dist,actual,expected)),
                metrics=metrics)


def inspect(doc,binary,kinds,nested=False):
    items=decode(doc,binary)
    assert len(items)==len(kinds),'missing or extra component'
    out=[]
    for k in kinds:
        if len(kinds)==1:
            name,ts=items[0]
        else:
            target=({1:'forma_mesh__island_0',101:'forma_mesh__island_1'} if len(kinds)==2
                    else {1:'plate',101:'plate__island_1'}).get(k,k)
            (name,ts),=[entry for entry in items if entry[0]==target]
        out.append(dict(name=name,**measure(ts,k,nested)))
    return out


def repack(doc,binary):
    raw=json.dumps(doc,separators=(',',':')).encode()
    raw+=b' '*(-len(raw)%4)
    return (struct.pack('<4sIII4s',b'glTF',2,28+len(raw)+len(binary),len(raw),b'JSON')+
            raw+struct.pack('<I4s',len(binary),b'BIN\0')+binary)


def hierarchy(doc,binary,kinds,stem):
    rig,head=([n for n in doc['nodes'] if n['name']==name][0] for name in ('rig','head'))
    rig.update(rotation=[0,1,0,0],scale=[2,1,.5])
    head['translation']=[.01,.004,.003]
    raw=repack(doc,binary)
    stem.with_suffix('.nested.glb').write_bytes(raw)
    nested=inspect(*unpack(raw),kinds,True)
    rejected=[]
    for case in ['missing','duplicate','rotation','cycle','shift','blocked','flip','remove','stretch']:
        d,b=deepcopy(doc),bytearray(binary)
        nodes={n['name']:n for n in d['nodes']}
        children=nodes['head']['children']
        if case=='missing': children.remove(d['nodes'].index(nodes['foil']))
        elif case=='duplicate': children.append(children[0])
        elif case=='rotation': nodes['rig'].pop('rotation')
        elif case=='cycle': children.append(d['nodes'].index(nodes['rig']))
        elif case=='shift': nodes['head']['translation'][0]+=.001
        else:
            part=nodes['bore' if case in ('blocked','flip') else 'plate']
            prim=d['meshes'][part['mesh']]['primitives'][0]
            a=d['accessors'][prim['indices'] if case=='flip' else prim['attributes']['POSITION']]
            start=d['bufferViews'][a['bufferView']].get('byteOffset',0)+a.get('byteOffset',0)
            if case=='flip':
                w={5123:2,5125:4}[a['componentType']]
                b[start:start+2*w]=b[start+w:start+2*w]+b[start:start+w]
            else:
                changes=0
                for i in range(a['count']):
                    at=start+12*i
                    x,y,z=struct.unpack_from('<fff',b,at)
                    if case=='blocked' and math.hypot(x,z)<1e-5:
                        tx,_,tz=part['translation']
                        struct.pack_into('<fff',b,at,.1-tx,y,.1-tz)
                        changes+=1
                    elif case!='blocked' and abs(z+1e-11)<1e-17:
                        struct.pack_into('<f',b,at+8,0 if case=='remove' else z*1.25)
                        changes+=1
                assert changes
                values=list(struct.iter_unpack('<fff',b[start:start+12*a['count']]))
                for key,op in [('min',min),('max',max)]:
                    a[key]=list(map(op,zip(*values)))
        bad=repack(d,b)
        stem.with_suffix('.'+case+'.glb').write_bytes(bad)
        try:
            inspect(*unpack(bad),kinds,True)
        except (ValueError,AssertionError) as exc:
            rejected.append([case,str(exc)])
        else:
            raise AssertionError('accepted '+case)
    return nested,rejected


def connected(raw, offset, lean=0):
    top=.02+lean*.001
    charts=decode(*unpack(raw))
    assert len(charts)==2, 'chart count'
    triangles=[t for _,ts in charts for t in ts]
    clouds=[{p for t in ts for p in t} for _,ts in charts]
    pts=clouds[0]|clouds[1]
    seam=clouds[0]&clouds[1]
    assert len(seam)==4 and len(pts)==20 and len(triangles)==36,'seam'
    assert all(abs(y-(offset+50)*.001-5e-12)<1e-15 for x,y,z in seam),'cut'
    for depth,x in product((0,.005),(0,(.02+top)/2)):
        assert min(math.dist(p,(x,(offset+50)*.001+5e-12,depth)) for p in seam)<=.1*PPM,'seam off the wall'
    assert not any(set(t)<=seam for t in triangles),'internal cap'
    edges=Counter((a,b) for t in triangles for a,b in zip(t,t[1:]+t[:1]))
    assert len(edges)==108 and all(a!=b and n==edges[b,a]==1 for (a,b),n in edges.items()),'pairing'
    reached={next(iter(pts))}
    for _ in pts:
        reached.update({b for a,b in edges if a in reached})
    assert reached==pts,'disconnected'
    terms=[]
    for t in triangles:
        a,b,c=([x,y-offset*.001,z] for x,y,z in t)
        ab,ac=([x-y for x,y in zip(p,a)] for p in (b,c))
        normal=[ab[i]*ac[j]-ab[j]*ac[i] for i,j in ((1,2),(2,0),(0,1))]
        assert math.hypot(*normal)>0,'degenerate'
        terms.append(sum(x*y for x,y in zip(a,normal))/6)
    volume=math.fsum(terms)
    assert abs(volume/(1e-5+lean*2.5e-7)-1)<=3*PPM,'volume'
    errors=[]
    world=[]
    for depth in (0,.005):
        for level in (offset,offset+100):
            base=level*.001
            group=sorted((x,y,z) for x,y,z in pts if abs(z-depth)<5e-9 and abs(y-base)<1e-9)
            assert len(group)==4,'profile'
            right=.02 if level==offset else top
            for p,ideal in zip(group,[(0,base,depth),(.01,base,depth),(.01,base+1e-11,depth),
                                      (right,base+1e-11,depth)],strict=True):
                assert all(abs(x-y)<=s*PPM+4*math.ulp(y) for x,y,s in zip(p,ideal,(top,.1,.005))),'corner'
                world.append(math.dist(p,ideal))
            rise=group[2][1]-group[1][1]
            err=abs(rise-1e-11)
            assert err<=1e-17,('rise',rise)
            errors.append(dict(level_mm=level,depth_m=depth,rise_m=rise,absolute_m=err,relative=err/1e-11))
    box=[(min(v),max(v)) for v in zip(*pts)]
    assert all(abs((b-a)/s-1)<=PPM for (a,b),s in zip(box,(top,.10000000001,.005)))
    return dict(sha256=sha256(raw).hexdigest(),bounds_m=box,max_world_error_m=max(world),
                vertices=len(pts),edges=len(edges)//2,faces=len(triangles),volume_m3=volume,rises=errors)


def fix_bounds(d,b):
    for m in d['meshes']:
        a=d['accessors'][m['primitives'][0]['attributes']['POSITION']]
        start=d['bufferViews'][a['bufferView']].get('byteOffset',0)+a.get('byteOffset',0)
        vals=list(struct.iter_unpack('<fff',b[start:start+12*a['count']]))
        for key,op in [('min',min),('max',max)]:
            a[key]=list(map(op,zip(*vals)))


def connected_trials(out,cmd):
    results=[]
    for lean,unit,offset,scene in product((0,1),('mm','m'),(1,-51,0),(False,True)):
        def u(v):
            return format(v if unit=='mm' else v/1000,'.15g')
        profile=[(0,0),(10,0),(10,1e-8),(20,1e-8),(20+lean,100+1e-8),(10,100+1e-8),(10,100),(0,100)]
        poly=','.join(f'({u(x)},{u(offset+y)})' for x,y in profile)
        source=f'units("{unit}")\np = extrude2d([{poly}],0,{u(5)})\n'
        name=f"{'slanted' if lean else 'connected'}-{unit}-{offset}-{'scene' if scene else 'single'}"
        dest=out/(name+'.glb')
        dest.with_suffix('.forma').write_text(source)
        args=cmd+['eval','--strict']+(['--scene'] if scene else [])+['--out',str(dest)]
        proc=subprocess.run(args,input=source,text=True,capture_output=True,timeout=30)
        assert proc.returncode==0,(name,proc.stderr)
        raw=dest.read_bytes()
        result=connected(raw,offset,lean)
        rejected=[]
        for mutation in ('crack','missing','scale','flip','collapse','stretch')+('bend',)*lean:
            d,b=unpack(raw)
            n=[n for n in d['nodes'] if 'mesh' in n][1]
            if mutation=='crack': n['translation'][2]+=1e-14
            elif mutation=='missing': del n['mesh']
            elif mutation=='scale': n['scale'][0]*=1.01
            elif mutation=='bend':
                # Move the wall's seam corners in both charts. Still one closed surface.
                b=bytearray(b)
                moved=0
                for n in (n for n in d['nodes'] if 'mesh' in n):
                    a=d['accessors'][d['meshes'][n['mesh']]['primitives'][0]['attributes']['POSITION']]
                    start=d['bufferViews'][a['bufferView']].get('byteOffset',0)+a.get('byteOffset',0)
                    for i in range(a['count']):
                        x,_,z=struct.unpack_from('<fff',b,start+12*i)
                        if abs(z)==1 and x*n['scale'][0]+n.get('translation',[0])[0]>.015:
                            struct.pack_into('<f',b,start+12*i,x*1.00002)
                            moved+=1
                assert moved
                fix_bounds(d,b)
            else:
                b=bytearray(b)
                p=d['meshes'][n['mesh']]['primitives'][0]
                a=d['accessors'][p['indices'] if mutation=='flip' else p['attributes']['POSITION']]
                start=d['bufferViews'][a['bufferView']].get('byteOffset',0)+a.get('byteOffset',0)
                if mutation=='flip':
                    w={5123:2,5125:4}[a['componentType']]
                    b[start:start+2*w]=b[start+w:start+2*w]+b[start:start+w]
                else:
                    for i in range(a['count']):
                        at=start+12*i+8
                        z=struct.unpack_from('<f',b,at)[0]
                        if 0<abs(z)<1e-7:
                            struct.pack_into('<f',b,at,z*(0 if mutation=='collapse' else 1.25))
                    vals=list(struct.iter_unpack('<fff',b[start:start+12*a['count']]))
                    for key,op in [('min',min),('max',max)]:
                        a[key]=list(map(op,zip(*vals)))
            bad=repack(d,b)
            if name=='connected-mm-1-single' or mutation=='bend' and name=='slanted-mm-1-single':
                (out/(mutation+'.glb')).write_bytes(bad)
            try:
                connected(bad,offset,lean)
            except AssertionError as e:
                rejected.append([mutation,str(e)])
            else:
                raise AssertionError('accepted '+mutation)
        results.append(dict(case=name,command=args,stdout=proc.stdout,rejected=rejected,**result))
    (out/'connected.json').write_text(json.dumps(results,indent=2,allow_nan=False))
    print('Connected profiles verified',len(results))


def refused_trials(out,cmd):
    """Slants the writer cannot keep must fail without a file, never flatten."""
    low,high=1.00000001,101.00000001
    steps=[(0,1),(10,1),(10,low),(20,low),(20,high),(10,high),(10,101),(0,101)]
    # The wall leans by 1 nm over 100 mm, below float32 detail at this size.
    taper=[(20.000001,y) if (x,y)==(20,high) else (x,y) for x,y in steps]
    # No axis lines up with the steps, so no single cut can carry both.
    turned=[((4*x-3*y)/5,(3*x+4*y)/5) for x,y in steps]
    trials=[]
    for shape,profile in [('taper',taper),('turned',turned)]:
        poly=','.join(f'({x:.15g},{y:.15g})' for x,y in profile)
        source=f'units("mm")\np = extrude2d([{poly}],0,5)\n'
        (out/f'refused-{shape}.forma').write_text(source)
        for suffix,flags in [('single.obj',[]),('single.glb',[]),('scene.glb',['--scene'])]:
            dest=out/f'refused-{shape}-{suffix}'
            args=cmd+['eval','--strict',*flags,'--out',str(dest)]
            proc=subprocess.run(args,input=source,text=True,capture_output=True,timeout=30)
            trials.append(dict(command=args,exit=proc.returncode,stdout=proc.stdout,stderr=proc.stderr,
                               written=dest.exists()))
            (out/'refused.json').write_text(json.dumps(trials,indent=2))
            if dest.suffix=='.obj':
                assert proc.returncode==0 and sum(s.startswith('v ') for s in dest.read_text().splitlines())==16
            else:
                assert proc.returncode!=0 and not dest.exists(),trials[-1]
                assert 'incompatible scales on one connected surface' in proc.stderr,trials[-1]
    print('Refused without a file',sum(t['exit']!=0 for t in trials))


def silent_trials(out,cmd):
    """Exports that used to report success after losing a detail."""
    tiny=1e-8
    def prism(points):
        return 'extrude2d(['+','.join(f'({x:.15g},{y:.15g})' for x,y in points)+'],0,5)'
    def notched(*lips):
        cuts=[p for x in sorted(lips,reverse=True) for p in ((x+tiny,51),(x-7,21),(x,51))]
        return prism([(0,1),(100,1),(100,51),*cuts,(0,51)])
    def wall(left,right):
        return prism([(0,0),(20,0),(20+right,100),(left,100)])
    three=prism([(0,0),(20,0),(20+tiny,100),(10+tiny,100),(10,.5),(tiny,100)])
    # name, parts, scene, outcome, corners per part, lean of each right wall
    cases=[('notch',[notched(63.7)],False,'kept',[14],None),
           ('two-notches',[notched(33.3,77.7)],False,'refused',None,None),
           ('lean',[wall(0,tiny)],False,'kept',[8],[tiny]),
           ('two-leans',[wall(-tiny,tiny)],False,'kept',[12],[tiny]),
           ('three-leans',[three],False,'warned',[12],None),
           ('pair',[wall(0,0),wall(0,tiny)],True,'kept',[8,8],[0,tiny]),
           ('pair-reversed',[wall(0,tiny),wall(0,0)],True,'kept',[8,8],[tiny,0])]
    records=[]
    for name,parts,scene,outcome,corners,leans in cases:
        source='units("mm")\n'+''.join(f'p{i} = {p}\n' for i,p in enumerate(parts))
        dest=out/f'silent-{name}.glb'
        dest.with_suffix('.forma').write_text(source)
        args=cmd+['eval','--strict']+(['--scene'] if scene else [])+['--out',str(dest)]
        proc=subprocess.run(args,input=source,text=True,capture_output=True,timeout=30)
        row=dict(case=name,command=args,exit=proc.returncode,stderr=proc.stderr,outcome=outcome)
        records.append(row)
        (out/'silent.json').write_text(json.dumps(records,indent=2))
        if outcome=='refused':
            assert proc.returncode!=0 and not dest.exists() and 'GLB precision' in proc.stderr,row
            continue
        assert proc.returncode==0,row
        doc,binary=unpack(dest.read_bytes())
        flat=doc['asset']['extras'].get('forma_flattened_faces',0)
        assert (flat>0)==('WARN: ' in proc.stderr)==(outcome=='warned'),row
        nodes=[ts for _,ts in decode(doc,binary)]
        bodies=nodes if scene else [[t for ts in nodes for t in ts]]
        assert len(bodies)==len(corners),(name,'parts')
        for i,ts in enumerate(bodies):
            pts={p for t in ts for p in t}
            assert len(pts)==corners[i],(name,'corners',len(pts))
            edges=Counter((a,b) for t in ts for a,b in zip(t,t[1:]+t[:1]))
            assert all(n==1 and edges[b,a]==1 for (a,b),n in edges.items()),(name,'not closed')
            if leans:
                right=[max(x for x,y,_ in pts if (y>.05)==top) for top in (True,False)]
                error=abs(right[0]-right[1]-leans[i]*.001)
                assert error<=1e-14,(name,'lean',right)
    print('Silent losses checked',len(cases))


def run(out,cmd):
    out.mkdir()
    records=[]
    for name,source,scene,kinds in fixtures():
        stem=out/name
        stem.with_suffix('.forma').write_text(source)
        path=stem.with_suffix('.glb')
        args=cmd+['eval','--strict']+(['--scene'] if scene else [])+['--out',str(path)]
        proc=subprocess.run(args,input=source,text=True,capture_output=True,timeout=30)
        row=dict(case=name,command=args,exit=proc.returncode,stdout=proc.stdout,stderr=proc.stderr)
        records.append(row)
        try:
            if proc.returncode:
                raise ValueError('writer rejected input')
            raw=path.read_bytes()
            row['sha256']=sha256(raw).hexdigest()
            doc,binary=unpack(raw)
            row['decoded']=[dict(name=n,triangles=len(ts),vertices=len({v for t in ts for v in t}))
                            for n,ts in decode(doc,binary)]
            row['parts']=inspect(doc,binary,kinds)
            if scene:
                row['nested'],row['rejected']=hierarchy(doc,binary,kinds,stem)
        except (ValueError,AssertionError,KeyError,IndexError,struct.error) as e:
            row['failure']=str(e) or type(e).__name__
        print(name,row.get('failure','verified'))
    (out/'results.json').write_text(json.dumps(records,indent=2,allow_nan=False)+'\n')
    if any('failure' in row for row in records):
        return True
    connected_trials(out,cmd)
    refused_trials(out,cmd)
    silent_trials(out,cmd)
    return False


if __name__=='__main__':
    parser=argparse.ArgumentParser()
    parser.add_argument('out',type=Path)
    parser.add_argument('cli',nargs='+')
    args=parser.parse_args()
    raise SystemExit(int(run(args.out,args.cli)))
