"""Independent tetrahedron-free unit cube fixture and damaged STL controls."""
import struct
import unittest
from boolean_parity import inspect, TRI


def cube(dx=0):
    points = [(x+dx, y, z) for x in (-1, 1) for y in (-1, 1) for z in (-1, 1)]
    faces = [(0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1),
             (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)]
    return [[points[i] for i in tri] for a, b, c, d in faces
            for tri in ((a, b, c), (a, c, d))]


def mesh(faces):
    return bytes(80) + struct.pack("<I", len(faces)) + b"".join(
        TRI.pack(0, 0, 0, *a, *b, *c, 0) for a, b, c in faces)


class Geometry(unittest.TestCase):
    def test_cube(self):
        self.assertTrue(inspect(mesh(cube()), 8, (-1, 1, 24))["ok"])

    def test_same_volume_wrong_place(self):
        result = inspect(mesh(cube(10)), 8, (-1, 1, 24))
        self.assertAlmostEqual(result["signed_volume"], 8, places=12)
        self.assertFalse(result["bounds_ok"])
        self.assertFalse(result["ok"])

    def test_invalid_geometry(self):
        faces = cube()
        for damaged in [faces[:-1], faces + faces[:1], [faces[0][::-1]] + faces[1:],
                        [face[::-1] for face in faces], faces + [[faces[0][0]]*3]]:
            self.assertFalse(inspect(mesh(damaged), 8, (-1, 1, 24))["ok"])
        self.assertFalse(inspect(mesh(faces), 8, (-1, 1, 25))["ok"])

    def test_invalid_encoding(self):
        for data in (b"", mesh([]), mesh(cube())[:-1], mesh(cube(float("nan")))):
            with self.assertRaises(ValueError):
                inspect(data, 8, (-1, 1, 24))
