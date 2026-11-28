# Geometry kernel (crate `ddc-geom`)

This file describes how the kernel stores shapes, which tolerances it uses, how booleans are
routed, and which rules every result must meet. Code comments refer to the section numbers
below. File and line references point to `crates/geom/src/` and may drift by a few lines.

## 1. Scope and representations

| Representation | Where | Use |
|---|---|---|
| Polyhedron (`csg::Body`): convex planar faces with tags | `csg.rs` | Booleans, forms, in-place bodies. A face tag is a stable name made of operation number and face index (`csg.rs:23`). |
| Triangle mesh (`mesh::Mesh`, f64) | `mesh.rs`, `mesh_ops.rs`, `mesh_repair.rs` | Display, sections, import, mesh booleans. `face_of` maps a triangle to its source face tag. |
| Half-edge B-rep (`brep::Solid`) | `brep.rs` | Extruded profiles only. `Origin::External` is reserved for bodies from another kernel (section 6). |
| Profiles with arcs (bulge) | `profile.rs`, `arc.rs`, `gsolid.rs` | Arcs stay exact until display. Chords are only for the view. |
| NURBS curves and surfaces | `nurbs.rs`, `nurbs/` | Rational, exact arcs. Tessellated by deflection (`nurbs/tess.rs`, `nurbs/trim.rs`). |
| Terrain | `topo.rs` | Constrained Delaunay surface, cut and fill volumes. |
| Exact B-rep for exchange | `crates/io/src/exact/` | Analytic and NURBS faces. Read and write of STEP and IFC only. The kernel does not run booleans on it. |

Units are metres. Angles are radians unless a name says degrees.

## 2. Tolerances

There is one length tolerance per call, passed explicitly as `Tol` (`math.rs:7`). Vertices and
edges have no tolerance of their own. There is no global epsilon.

| Constant | Value | Where | Meaning |
|---|---|---|---|
| `Tol::default().length` | 1e-6 m | `math.rs:14` | Welding, side of a plane, closedness checks. |
| `Tol::default().angle` | 1e-9 | `math.rs:14` | Parallel and coplanar tests on directions. |
| Coplanar normals | `dot > 1 - 1e-9` | `csg.rs:303`, `csg.rs:588` | Faces with the same tag count as one flat face. |
| Weld floor | `max(tol, 1e-12)` | `csg.rs:352`, `:458`, `:495`, `:606` | The welder never uses a smaller cell. |
| Empty volume | 1e-9 m3 | `csg_check.rs:84` | A result below this is "empty" (slivers of touching faces). |
| Predicate range | `1e-150 ..= 1e150` | `predicates.rs:23` | Coordinates outside this range are not valid for exact predicates. |
| Repair passes | 50 | `mesh_repair.rs:21` | Upper bound of mesh repair iterations. |
| Mesh path switch | 4096 face pairs | `csg2.rs:39` | Product of the face counts of both operands (section 3). |
| Whole millimetre key | 1e-3 m | `math.rs:34`, `:39` | `snap_mm` and `to_mm`: exact integer keys for shared coordinates. |

Rules:

- A side test uses `tol.length`. Inside the uncertainty band the exact `orient3d` decides
  (`csg.rs:9`, `predicates.rs:138`). `orient2d` and `orient3d` try a fast f64 path with an error
  bound and fall back to exact arithmetic (`predicates.rs:9`).
- Input to the kernel should be rounded to the grid the caller works on (whole millimetres in
  the app). Faces that differ by less than the tolerance are treated as one plane.

## 3. Booleans

Entry points: `csg_check::routed_boolean` (no checks), `checked_boolean` and
`checked_boolean_noted` (with checks and reasons), `Body::boolean` (BSP, direct).

### 3.1 Planar BSP (`csg.rs`)

- Faces are split by a BSP tree over face planes. The splitter is the plane with the fewest cuts.
- The result is welded: close vertices merge, T-junctions are inserted, degenerate faces are
  dropped (`csg.rs:339`).
- Work grows with the product of the face counts, and splits happen in f64.
- If the weld counts an odd edge and the result does not validate while both operands do, the
  mesh path is tried and its result is used when it validates (`csg.rs:308`).

### 3.2 Mesh path (`csg2.rs`)

- Triangle pairs come from a bounding box hierarchy. Each pair is classified with exact
  `orient3d` on the input coordinates.
- Intersection points are stored symbolically (vertex, edge x face, edge x edge), so every
  triangle that shares a point gets the same point. Coordinates are rounded to f64 only at the end.
- Each touched triangle is retriangulated with the points and segments as constraints. Patches
  are classified by exact ray parity against the other operand. Coplanar pieces use containment
  and normal direction.
- Face tags are kept: an output triangle has the `face_of` of the input triangle it came from.
- Errors (`MeshBoolError`): operand open, non-finite, degenerate triangle, self-intersecting,
  split failed, result open. None of them returns a partial body.

### 3.3 Routing

`routed_boolean` takes the mesh path when `faces_a * faces_b >= 4096` (`csg2::prefers_mesh`).
Smaller pairs use the BSP path. When the mesh path refuses a pair, the BSP path runs and the
refusal is returned as a `Loss` note with the reason, never silently. A stop request (see
section 9) ends the call without a fallback and returns an empty body.

### 3.4 Checked booleans (`csg_check.rs`)

`checked_boolean` first requires both operands to be closed (every edge used equally often in
both directions). It then routes, and refuses the result when it is empty or invalid.

| `BoolReason` | When |
|---|---|
| `OpenOperand { which, err }` | Operand `a` or `b` is open, has non-finite coordinates, or has no faces. |
| `EmptyResult { op }` | The result is empty or has volume of at most 1e-9 m3: a disjoint intersection, or a tool that swallows the body. |
| `InvalidResult { op, err }` | The result is not a manifold solid. Typical case: two bodies that touch along one edge only. |

`BodyError` values: `OpenEdge`, `NonManifold`, `NonFinite`, `Empty`. The reason text is meant
to be shown to the user or returned to a tool caller as is.

## 4. B-rep

`brep::Solid` is a half-edge structure in flat arrays (`brep.rs`). It is built from a profile
extrusion. Every face keeps an `Origin` (`Bottom`, `Top`, `Side { ring, edge }`, `External`) so
names survive edits. `validate` returns `ValidateError` for broken twins or loops.

## 5. Layered strips, rooms and elements

- Walls are layered strips. `layered::join` (`layered.rs`) builds L, T and X joints in plan by
  layer priority. `cut::cut_walls` (`cut.rs`) cuts openings and slabs out of the layers.
- A wall body is a convex plan region extruded between a bottom and a top, so it is closed by
  construction.
- Rooms are faces of the planar subdivision of wall footprint contours (`rooms.rs`).
- Roofs, stairs, forms and the feature tree build `Body` values through `mass.rs` and `gsolid.rs`.

## 6. External bodies

The kernel does not read foreign solids itself. Imported solids reach it as meshes. Exact
faces from files stay in `crates/io/src/exact` and are written back unchanged. `Origin::External`
marks a B-rep face that came from outside, but the path is not used yet.

## 7. Budgets

`benches/kernel.rs` prints a table of measured time against budget for the main operations.
Run it with `cargo bench -p ddc-geom --bench kernel`. Treat the table as the source of the
numbers, not this file.

## 8. Invariants

Every solid that leaves a kernel call must satisfy these:

1. Coordinates are finite.
2. Every edge has one forward and one reverse use (after welding and T-junction insertion).
   This is `Body::validate`. `check_closed` allows edge contact and is only for operands.
3. Face normals point out of the solid. The volume is positive.
4. Faces are convex and planar. Tags are kept by every operation that keeps the face.
5. No operation returns a partial result after a stop request.
6. A refusal carries a reason that names the operand or the operation.

For booleans on closed solids A and B (checked by `crates/geom/tests/bool_props.rs`):

- vol(A union B) + vol(A common B) = vol(A) + vol(B)
- vol(A minus B) = vol(A) - vol(A common B)
- The BSP path and the mesh path give the same volume.
- Union, common and subtract of a body with itself give A, A and nothing.

## 9. Determinism and cancellation

- The same input gives the same output on the same build. Tags and geometry do not depend on
  thread count or on the order of hash map iteration. Where a hash map is used for lookup
  (`csg2.rs`), results are sorted or keyed by index before output.
- Ordering of faces follows the input order, then the order of splitting.
- Exact predicates give the same sign on every machine. Rounding to f64 happens once, at the end.
- Long operations check `cancel::requested` (`cancel.rs`). A stop is cooperative. The caller
  that started the work checks the flag and drops the result.

## 10. Known limits

- The planar BSP path can leave an open sliver where small faces meet at a very shallow angle.
  The checked path catches it and tries the mesh path.
- Two bodies that touch along an edge only give a non-manifold union. It is refused, not repaired.
- A subtract can leave two parts joined by one edge. The volume is right, the body is not a
  manifold, and `checked_boolean` refuses it as `InvalidResult`.
- The mesh path refuses an operand that intersects itself.
- The mesh path is exact on the numbers it gets, so two bodies that were turned by one rotation
  and now touch only up to rounding show real slivers. It then answers `OpenResult` (case 42 of
  `bool_props.rs`) or, in the worst case, returns a body with open edges and a wrong volume
  (cases 1780 and 2019, seed `0xB001EA11`). `routed_boolean` passes the second form
  on; `checked_boolean` catches it and answers `InvalidResult`. Both are kept as ignored tests in `crates/geom/tests/bool_props.rs`.
- Fillets and chamfers in the feature tree are segmented, not exact (`feature/ops.rs:126`).
- The B-rep holds extrusions only. NURBS faces have no booleans.
- Hidden lines for meshes are approximate, and are skipped above 20000 triangles
  (`crates/model/src/mesh_edit.rs:31`).
- Import booleans are partial: only union (as a merge) and half-space differences are done
  (`crates/io/src/ifc/import/tess.rs:2392`).
- Coordinates far from the origin lose precision in f64 sections and in the f32 render path.
  Tests with geo-referenced models are still to be added.
