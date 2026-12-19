# Graph Report - KefDomainV3  (2026-12-19)

## Corpus Check
- 26 files · ~52,617 words
- Verdict: corpus is large enough that graph structure adds value.
- Unclassified: 4 file(s) not represented in the graph (top: (none) 2, .graphify-bak 1, .canvas 1)

## Summary
- 438 nodes · 998 edges · 20 communities (17 shown, 3 thin omitted)
- Extraction: 98% EXTRACTED · 2% INFERRED · 0% AMBIGUOUS · INFERRED: 18 edges (avg confidence: 0.83)
- Token cost: 0 input · 0 output

## Graph Freshness
- Built from commit: `c4f0c045`
- Run `git rev-parse HEAD` and compare to check if the graph is stale.
- Run `graphify update .` after code changes (no API cost).

## Community Hubs (Navigation)
- page.tsx
- Index
- artist.rs
- main.rs
- placement.rs
- artist.py
- studio.rs
- geometry.rs
- intent.rs
- studio_schema.rs
- compilerOptions
- package.json
- page.tsx
- dependencies
- next
- scripts
- Start-KefDomain.ps1
- App
- kefdomain

## God Nodes (most connected - your core abstractions)
1. `Index` - 30 edges
2. `App` - 23 edges
3. `construct()` - 18 edges
4. `Bounds` - 16 edges
5. `Scene` - 15 edges
6. `compilerOptions` - 15 edges
7. `Part` - 14 edges
8. `Archive` - 13 edges
9. `Custom` - 13 edges
10. `Geometry` - 13 edges

## Surprising Connections (you probably didn't know these)
- `Proposal` --references--> `Part`  [EXTRACTED]
  engine/src/studio.rs → engine/src/placement.rs
- `bounds_components()` --references--> `Object`  [INFERRED]
  engine/src/artist.rs → engine/src/spatial.rs
- `span_uses_both_required_ends_and_derives_height()` --calls--> `construct()`  [INFERRED]
  engine/src/intent.rs → engine/src/placement.rs
- `lathe()` --calls--> `cross()`  [INFERRED]
  engine/src/placement.rs → engine/src/geometry.rs
- `MaterialRevision` --references--> `Finish`  [EXTRACTED]
  engine/src/studio.rs → engine/src/placement.rs

## Import Cycles
- 2-file cycle: `engine/src/geometry.rs -> engine/src/placement.rs -> engine/src/geometry.rs`

## Communities (20 total, 3 thin omitted)

### Community 0 - "page.tsx"
Cohesion: 0.25
Nodes (9): clock, colors, Entry(), Indicator(), metric(), number, phases, Workbench() (+1 more)

### Community 1 - "Index"
Cohesion: 0.13
Nodes (12): Anchor, Bounds, Candidate, Cell, DIRECTIONS, Hit, Index, Mesh (+4 more)

### Community 2 - "artist.rs"
Cohesion: 0.06
Nodes (21): AUTHOR, bounds_components(), candidate_rank(), CRITIC, DIRECTOR, extracts_script_after_reasoning_and_fences(), python(), ranks_connected_drafts_above_detached_ones() (+13 more)

### Community 3 - "main.rs"
Cohesion: 0.07
Nodes (13): ApiError, ArtDirection, Decision, Add, Finish, Inspect, Draft, DRAFT (+5 more)

### Community 4 - "placement.rs"
Cohesion: 0.09
Nodes (31): adaptive_xyz_places_512_targets_on_transformed_facets(), BooleanOperation, Difference, Intersect, Union, color(), construct(), Construction (+23 more)

### Community 5 - "artist.py"
Cohesion: 0.10
Nodes (15): area(), beam(), execute(), frame(), material(), solid(), build(), capture() (+7 more)

### Community 6 - "studio.rs"
Cohesion: 0.11
Nodes (21): Camera, constrain_missed_samples(), FINAL_SIZE, Light, MaterialRevision, PART, Plan, PLAN (+13 more)

### Community 7 - "geometry.rs"
Cohesion: 0.21
Nodes (18): build(), caps_and_sides(), cross(), Custom, CurveSweep, Extrude, Inset, Loft (+10 more)

### Community 8 - "intent.rs"
Cohesion: 0.19
Nodes (20): clearance(), exact_sector_and_crease_cannot_be_replaced_with_face_anchors(), Feature, feature(), Center, Crease, Sector, Surface (+12 more)

### Community 9 - "studio_schema.rs"
Cohesion: 0.24
Nodes (20): art_direction(), art_review(), construction_schema_requires_samples_for_both_planned_faces(), CUSTOM, custom(), face(), finish_schema(), list() (+12 more)

### Community 10 - "compilerOptions"
Cohesion: 0.11
Nodes (17): compilerOptions, allowJs, esModuleInterop, incremental, isolatedModules, jsx, lib, module (+9 more)

### Community 11 - "package.json"
Cohesion: 0.18
Nodes (14): @types/node, @types/react, @types/react-dom, @types/three, typescript, devDependencies, @types/node@^24, @types/react@^19 (+6 more)

### Community 12 - "page.tsx"
Cohesion: 0.18
Nodes (13): Anchor, Bounds, Cell, EventEntry, Vec, Workspace, World, Canvas (+5 more)

### Community 13 - "dependencies"
Cohesion: 0.22
Nodes (9): lucide-react, react, react-dom, three, dependencies, lucide-react@^0.577.0, react@19.2.0, react-dom@19.2.0 (+1 more)

### Community 14 - "next"
Cohesion: 0.25
Nodes (4): next, metadata, config, next@16.5.3

### Community 15 - "scripts"
Cohesion: 0.50
Nodes (4): scripts, build, dev, start

### Community 18 - "App"
Cohesion: 0.12
Nodes (17): App, load_baseline(), measure(), render(), App, Entry, JobRequest, main() (+9 more)

## Knowledge Gaps
- **23 isolated node(s):** `kefdomain`, `Applied`, `Add`, `Finish`, `Inspect` (+18 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 130 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **3 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Index` connect `Index` to `artist.rs`, `main.rs`, `placement.rs`, `studio.rs`, `intent.rs`, `App`?**
  _High betweenness centrality (0.114) - this node is a cross-community bridge._
- **Are the 3 inferred relationships involving `construct()` (e.g. with `span_uses_both_required_ends_and_derives_height()` and `.run()`) actually correct?**
  _`construct()` has 3 INFERRED edges - model-reasoned connections that need verification._
- **What connects `kefdomain`, `Applied`, `Add` to the rest of the system?**
  _23 weakly-connected nodes found - possible missing edges._
- **Should `Index` be split into smaller, more focused modules?**
  _Cohesion score 0.13043478260869565 - nodes in this community are weakly interconnected._
- **Why does `Part` connect `placement.rs` to `main.rs`, `studio.rs`, `geometry.rs`, `intent.rs`?**
  _High betweenness centrality (0.049) - this node is a cross-community bridge._
- **Should `artist.rs` be split into smaller, more focused modules?**
  _Cohesion score 0.0595959595959596 - nodes in this community are weakly interconnected._
- **Why does `Scene` connect `App` to `Index`, `artist.rs`, `main.rs`, `placement.rs`, `intent.rs`?**
  _High betweenness centrality (0.040) - this node is a cross-community bridge._