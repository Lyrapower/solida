"""The tangency cases and their expected results, computed without the engine.

Every case is a forma script plus the exact answer for the faceted solids it describes:
forma's cyl(r, h, segs=n) is a prism over a regular n-gon of circumradius r, so volumes come
from polygon areas (shoelace) and convex clipping (Sutherland-Hodgman) in plain Python.
"""
import math

PI = math.pi


def ngon(r, n, rot_deg=0.0):
    a0 = math.radians(rot_deg)
    return [(r * math.cos(2 * PI * i / n + a0), r * math.sin(2 * PI * i / n + a0)) for i in range(n)]


def area(p):
    return 0.5 * sum(p[i][0] * p[(i + 1) % len(p)][1] - p[(i + 1) % len(p)][0] * p[i][1] for i in range(len(p)))


def clip(subject, clipper):
    """Intersection of two convex counter-clockwise polygons."""
    out = list(subject)
    for i in range(len(clipper)):
        a, b = clipper[i], clipper[(i + 1) % len(clipper)]
        side = lambda p: (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])  # noqa: E731
        inp, out = out, []
        for j in range(len(inp)):
            p, q = inp[j], inp[(j + 1) % len(inp)]
            sp, sq = side(p), side(q)
            if sp >= 0:
                out.append(p)
            if (sp >= 0) != (sq >= 0):
                t = sp / (sp - sq)
                out.append((p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])))
    return out


def prism(r, h, n):
    return area(ngon(r, n)) * h


def tube_plus_core(core_segs, rot_deg=0.0):
    """cyl(2,2,64) minus a radius-1 64-gon bore, plus a radius-1 core (height 2)."""
    outer, bore, core = ngon(2, 64), ngon(1, 64), ngon(1, core_segs, rot_deg)
    return 2 * (area(outer) - area(bore) + area(clip(core, bore)))


SQUARE_BORE = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]


def diamond_plug(r):
    """box(4,4,1) minus a 2x2 square through-bore, plus a height-1 prism over the diamond
    |x| + |y| <= r (forma's cyl(r, 1, segs=4): a square of circumradius r, corners on the axes)."""
    return 1 * (16 - 4 + area(clip(ngon(r, 4), SQUARE_BORE)))


# id, title, script, expected volume, expected shells, expected genus, kind
#   kind "exact"  : the faceted input has one right answer and an agent means exactly that
#   kind "intent" : the exact answer is right for the input but probably not what was meant
CASES = [
    ("core_in_bore", "Core added into the exact bore of a tube (same 64 segments)",
     "p = cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)) | add(cyl(1, 2, segs=64))",
     tube_plus_core(64), 1, 0, "exact"),
    ("core_in_bore_48_vs_64", "48-segment core into a 64-segment bore (facets cross)",
     "p = cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)) | add(cyl(1, 2, segs=48))",
     tube_plus_core(48), 1, None, "exact"),
    ("tube_onto_core", "Tube whose bore equals the core radius, added onto the core",
     "p = cyl(1, 2, segs=64) | add(cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)))",
     tube_plus_core(64), 1, 0, "exact"),
    ("shared_side_wall", "Two equal coaxial cylinders overlapping along z",
     "p = cyl(1, 2, segs=64) | add(cyl(1, 2, segs=64), at=(0,0,1))",
     prism(1, 3, 64), 1, 0, "exact"),
    ("face_on_face", "Box face exactly on a cylinder's flat end",
     "p = cyl(1, 2, segs=64) | add(box(1,1,1), at=(0,0,1.5))",
     prism(1, 2, 64) + 1, 1, 0, "exact"),
    ("line_contact", "Box side touching a cylinder along one edge",
     "p = cyl(1, 2, segs=64) | add(box(2,2,2), at=(2,0,0))",
     prism(1, 2, 64) + 8, 2, 0, "exact"),
    ("point_contact", "Two cubes touching at one corner",
     "p = box(2,2,2) | add(box(1,1,1), at=(1.5,1.5,1.5))",
     9.0, 2, 0, "exact"),
    ("core_rotated_1e-7_deg", "Core rotated 1e-7 degrees inside its bore",
     "p = cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)) | add(cyl(1, 2, segs=64) | rot(0,0,1e-7))",
     tube_plus_core(64, 1e-7), 1, 64, "intent"),
    # The diamond-plug family was drafted by dots for brep-bench (analytic answer: volume 31/2,
    # area 51 + 2*sqrt(2), four triangular through-holes, each 1/8).
    ("diamond_plug", "Diamond plug in a square bore, leaving four triangular through-holes",
     "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1.5, 1, segs=4))",
     diamond_plug(1.5), 1, 4, "exact"),
    ("diamond_plug_tips_touch_bore", "Diamond whose four tips touch the bore walls (line contact)",
     "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1, 1, segs=4))",
     diamond_plug(1), 2, 1, "exact"),
    ("diamond_plug_tips_1_1024_deep", "Diamond tips 1/1024 into the stock (interference 1/262144)",
     "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(1.0009765625, 1, segs=4))",
     diamond_plug(1.0009765625), 1, 4, "exact"),
    ("diamond_plug_covers_bore", "Diamond whose edges pass exactly through the bore corners",
     "p = box(4,4,1) | cut(box(2,2,2)) | add(cyl(2, 1, segs=4))",
     diamond_plug(2), 1, 0, "exact"),
]
