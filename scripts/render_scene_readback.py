"""Render a small, silent README GIF from the actual default-scene GLBs.

Optional presentation dependencies: Python 3.10+, numpy, Pillow, vtk and FFmpeg.
Run from the checkout root: python3 scripts/render_scene_readback.py OUT_DIR
The smoke remains dependency-free (Node.js only). This is a diagnostic flat-shaded
render from independently decoded geometry, not a PBR preview or kernel benchmark.
"""
from pathlib import Path
import argparse
import hashlib
import math
import subprocess
import numpy as np
from PIL import Image, ImageDraw, ImageFont
import vtk
from vtk.util.numpy_support import vtk_to_numpy

FIXTURE = '''
base = box(3, 3, 0.4, z0=0) | mat("wood", color=(0.25, 0.16, 0.10))
steam = sphere(0.5, at=(0, 0, 1.2)) | mat("steam", color=(1, 1, 1), alpha=0.3, double_sided=true)
'''
EXPECTED = [(-1.5, 1.5, 0., .4, -1.5, 1.5),(-.5,.5,.7,1.7,-.5,.5)]

def read_parts(path, expected):
    reader=vtk.vtkGLTFReader()
    reader.SetFileName(str(path))
    reader.Update()
    it=reader.GetOutput().NewIterator()
    it.VisitOnlyLeavesOn(); it.SkipEmptyNodesOn(); it.InitTraversal()
    parts=[]
    while not it.IsDoneWithTraversal():
        mesh=it.GetCurrentDataObject()
        if mesh.IsA("vtkPolyData") and mesh.GetNumberOfCells()>0:
            pts=vtk_to_numpy(mesh.GetPoints().GetData()).copy()
            faces=[]
            for i in range(mesh.GetNumberOfCells()):
                cell=mesh.GetCell(i)
                assert cell.GetNumberOfPoints()==3
                faces.append([cell.GetPointId(j) for j in range(3)])
            parts.append((tuple(mesh.GetBounds()),pts,np.array(faces)))
        it.GoToNextItem()
    got=sorted(p[0] for p in parts)
    assert len(got)==len(expected) and np.allclose(got,sorted(expected),atol=1e-6,rtol=0), (path,got)
    print(path.name, len(parts), "parts", hashlib.sha256(path.read_bytes()).hexdigest())
    return parts

def render_panel(draw, parts, cx, theta):
    # Camera rotates around glTF Y-up. Identical scale, angle, and translation in both panels.
    y=np.array([0.,1.,0.]); toward=np.array([math.cos(theta),.46,math.sin(theta)])
    toward/=np.linalg.norm(toward)
    right=np.cross(y,toward); right/=np.linalg.norm(right)
    up=np.cross(toward,right)
    m=np.stack([right,up,toward],axis=1)
    origin=np.array([0.,.68,0.])
    def project(p):
        q=(p-origin)@m
        return np.stack([cx+q[:,0]*52,195-q[:,1]*52,q[:,2]],axis=1)
    # Reference grid is a labeled floor guide rather than part geometry.
    for k in range(-2,3):
        for line in [[(k,0,-2),(k,0,2)],[(-2,0,k),(2,0,k)]]:
            q=project(np.asarray(line,float)); draw.line([tuple(q[0,:2]),tuple(q[1,:2])],fill="#233745",width=1)
    triangles=[]
    light=np.array([.35,.8,.5]); light/=np.linalg.norm(light)
    for bounds,points,faces in parts:
        q=project(points); is_base=bounds[2]<.1
        color=np.array([224,158,94] if is_base else [105,210,232])
        for f in faces:
            p=points[f]; v=q[f]
            nn=np.cross(p[1]-p[0],p[2]-p[0])
            length=np.linalg.norm(nn)
            if length<1e-10: continue
            nn/=length
            shade=.51+.49*max(0.,float(nn@light))
            c=tuple(np.rint(color*shade).astype(int))
            triangles.append((float(v[:,2].mean()),[tuple(i[:2]) for i in v],c))
    for _,poly,col in sorted(triangles,key=lambda t:t[0]):
        draw.polygon(poly,fill=col)

def main():
    p=argparse.ArgumentParser();p.add_argument("out",type=Path);a=p.parse_args()
    root=Path(__file__).resolve().parents[1];out=a.out.resolve();out.mkdir(parents=True,exist_ok=True)
    subprocess.run(["node","tests/scene_glb_smoke.mjs"],cwd=root,check=True)
    for name,extra in [("one",[]),("two",["--scene"])]:
        subprocess.run(["node","bin/forma.mjs","eval","--strict",*extra,"--out",str(out/f"{name}.glb")],input=FIXTURE,text=True,cwd=root,check=True)
    one=read_parts(out/"one.glb",EXPECTED[1:]);two=read_parts(out/"two.glb",EXPECTED)
    def font(size,bold=False):
        return ImageFont.truetype("DejaVuSans-Bold.ttf" if bold else "DejaVuSans.ttf",size)
    W,H=720,354
    for frame in range(30):
        im=Image.new("RGB",(W,H),"#101e2b");d=ImageDraw.Draw(im)
        d.text((20,14),"SOLIDA  /  ACTUAL EXPORT READBACK",font=font(12,True),fill="#79e5d7")
        d.text((20,37),"Same script. Different export.",font=font(28,True),fill="#f2f7fb")
        for x,stroke in [(20,"#435369"),(368,"#53c8b2")]:
            d.rounded_rectangle((x,84,x+332,313),radius=13,fill="#0b1521",outline=stroke,width=2)
        d.text((33,97),"DEFAULT GLB",font=font(14,True),fill="#b6c7d6")
        d.text((381,97),"WITH --scene",font=font(14,True),fill="#b6c7d6")
        theta=math.pi/4+2*math.pi*frame/30
        render_panel(d,one,186,theta);render_panel(d,two,534,theta)
        d.text((33,277),"1 part",font=font(22,True),fill="#f6bf8c")
        d.text((381,277),"2 parts",font=font(22,True),fill="#7ce6ce")
        d.text((20,327),"Actual GLB triangles • VTK readback • flat-shaded diagnostic",font=font(12),fill="#bed0db")
        im.save(out/f"frame-{frame:03}.png")
    cmd=["ffmpeg","-hide_banner","-loglevel","error","-y","-framerate","5","-i",str(out/"frame-%03d.png"),"-vf","split[a][b];[a]palettegen=max_colors=64[p];[b][p]paletteuse=dither=none","-loop","0",str(out/"scene-readback.gif")]
    subprocess.run(cmd,check=True)
    gif=Image.open(out/"scene-readback.gif")
    assert gif.n_frames==30 and gif.size==(W,H)
    for i in range(gif.n_frames): gif.seek(i); gif.convert("RGB").load()
    print("GIF verified:",gif.n_frames,"frames",gif.size,"SHA256",hashlib.sha256((out/"scene-readback.gif").read_bytes()).hexdigest())

if __name__=="__main__": main()
