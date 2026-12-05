# Solida: known issues

Behaviour of the exact kernel that is correct as arithmetic but probably not what a modeller or
an agent meant. Each entry has a reproduction and the current state.

## 1. A faceted core rotated by a hair inside its bore leaves hairline tunnels

```
p = cyl(2, 2, segs=64) | cut(cyl(1, 3, segs=64)) | add(cyl(1, 2, segs=64) | rot(0,0,1e-7))
```

| kernel | result |
| --- | --- |
| legacy | valid, genus 0, volume 25.0923879244 (the bore is closed by moving vertices) |
| exact | valid, **genus 64**, volume 25.0923879241 |

The core and the bore are both 64-gons on the same circle. Rotate the core by 1e-7 degrees and
the two polygons cross at every facet. That leaves 64 slivers, each about 1e-9 wide, between a
core chord and a bore corner. Each sliver runs the full height, so it is a through hole. The
exact kernel reports exactly that: 64 through holes. The input really does contain those gaps,
so the result is correct. But anyone who placed a core "in its bore" expects a solid cylinder.

The coordinate weld does not catch this. It works per axis: it merges a coordinate value of a
tool with a value of the part that lies within the weld distance on the same axis. A rotation
changes both x and y of each vertex by different amounts, so nothing lines up per axis.

Current state: **open**. The result is honest about the input and not snapped. What gives it
away is `g=64` in the eval report on a part that should have genus 0. Options under
consideration:

- a lint that flags through holes narrower than a set width;
- a vertex-to-face weld for tool features within the weld distance of a part face.

The second one moves geometry, so it needs the same "report every move" contract as the
current weld.

Without the rotation (same tessellation, same phase) and with different tessellations
(48 against 64), the result is exact. Both have regression tests in
`crates/forma-lang/tests/solida_exact_kernel.rs`: `core_into_bore_with_different_tessellation_is_exact`.
