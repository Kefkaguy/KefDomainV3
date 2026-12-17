# KefDomain V3

KefDomain is a local Blender construction workbench. A Rust service measures the live Blender scene, sends revisioned Adaptive XYZ evidence to one local model, and builds the resulting parts through Blender MCP. The Next.js workbench shows the measured mesh, refinement depths, anchors, construction plan, solver residuals and verified commits.

## Start on Windows

Install Rust 1.93 or later, Node.js 24, Blender with a Blender MCP add-on that supports the local `execute_code` socket command, and a current `llama-server.exe` on your path.

```powershell
.\scripts\Start-KefDomain.ps1
```

Open [the workbench](http://127.0.0.1:3000). Enable and start the MCP server in the Blender sidebar for the scene you want to edit. To open a new Blender process with its installed MCP add-on, use `-StartBlender`. You can also pass `-BlenderExe` and `-BlendFile`. Add-on installations outside Blender's user add-on directory can set `KEF_BLENDER_ADDON` to the add-on file.

The launcher selects Qwen3.5-4B Q6_K from `$env:USERPROFILE/AIModels/llama`. `-ModelFile` selects another GGUF. For a split model, pass the first shard. `-GpuLayers 0` starts CPU inference. A running local OpenAI-compatible inference server can be reused through `KEF_MODEL_URL`. It must expose `/models` and JSON-mode `/chat/completions`. The default URL is `http://127.0.0.1:8081/v1`. The Blender MCP and Rust port defaults are 9876 and 4710. Set `KEF_BLENDER_PORT` or `KEF_API_PORT` before launching to change them. Launcher logs are under `.runtime/`.

Try asking for a small cylinder on top of the default Blender cube, then a sphere on top of that cylinder. The second stage receives the cylinder's measured surface from its post-commit revision. For precise attachments, use names such as “Rail top front right sector”, “Bracket crease 3”, or “span from Lower Joint right to Upper Joint left”. Rust resolves those references from the live scene, pins them for the stage, and rejects missing or ambiguous targets before sending geometry to Blender. A span derives its length from the two measured endpoints. Save the resulting scene in Blender.

## V2 diagnosis and V3 design

The review used [V2 at 0f063188](https://github.com/Kefkaguy/KefDomainV2/tree/0f063188be4c556986b46090af7752cd1647e833).

| V2 behavior | V3 behavior |
| --- | --- |
| The breadth-first adaptive query in [spatial/src/main.rs](https://github.com/Kefkaguy/KefDomainV2/blob/0f063188be4c556986b46090af7752cd1647e833/spatial/src/main.rs#L811-L881) split surface cells against one extent threshold and a shared budget. | A nearest-triangle BVH gives distance bounds for pruning. A priority queue allocates splits by error relative to local tolerance. Competing facet normals trigger a fourfold tighter target. Each leaf reports its bound, and exhausted leaves remain unresolved. |
| The agent appended optional spatial focus only when its prompt budget allowed it. It could dispatch its own Blender Python edits. See [agent.py](https://github.com/Kefkaguy/KefDomainV2/blob/0f063188be4c556986b46090af7752cd1647e833/server/kefdomain/agent.py#L915-L930) and its [edit dispatch](https://github.com/Kefkaguy/KefDomainV2/blob/0f063188be4c556986b46090af7752cd1647e833/server/kefdomain/agent.py#L492-L543). | Every inference turn receives a fresh revision, scene bounds and an XYZ catalog with points, normals, object bounds and feature counts. Larger catalogs are accessible by object and page. The model supplies dimensions and selects issued anchor IDs. Rust owns absolute coordinates, vertices and the edit path. |
| An optional geometry query could produce evidence independently of construction. | Each placement resolves its measured target in a local adaptive cell, runs PBD, checks the float32 precision budget, and commits only against the captured Blender digest. Blender reads the output mesh back and reports measured deviation. |

The solver implements the inverse-mass-weighted projection from Müller et al. [*Position Based Dynamics*, page 4, §3.3, equations 8 and 9](https://matthias-research.github.io/pages/publications/posBasedDyn.pdf#page=4).

```text
s = C(p) / Σj (wj ‖∇j C(p)‖²)
Δpi = −s wi ∇i C(p)
```

The construction contact position projects a movable part center against a pinned measured target along its normal and tangent frame. A span uses two measured anchors. The paper supplies the projection method. The BVH, error-driven adaptive subdivision, revision protocol and inference loop are V3's design.

## Current scope

- Add boxes, cylinders, cones and spheres on measured surfaces, feature anchors or scene datums. Two-anchor spans derive their axis and length from measured endpoints.
- Use world-space evaluated Blender meshes, including supported evaluated instances. Rust computes normals from transformed triangle winding and identifies crease, boundary and non-manifold edges.
- Keep one Rust-controlled plan with one local model. Blender edits advance the plan only after a verified commit. External scene edits trigger re-indexing, and a stale commit returns the new scene to the planner.
- The current modeling actions are additive. The app has text briefs, placement constraints and a capped scene survey. Global collision and structural simulation, mesh surgery and image input are outside the implemented action set.

## Verification

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked -- --nocapture
npm --prefix web ci
npm --prefix web run build
```

The synthetic precision test places 512 targets on transformed closed facets at tolerances from `1e-3` to `1e-5` Blender units. It independently checks closest points, surface normals, the adaptive bound, solver residual and the base center after float32 conversion. This fixture is separate from the reported V2 benchmark.

The live smoke test uses Blender 4.5, the installed MCP add-on and Qwen3.5-4B Q6_K. Starting from the default cube, it verifies a cylinder and sphere in separate revisions at `0.0001` tolerance, with both measured Blender mesh round-trip errors below `6e-8` units.

The complex transfer-station fixture starts with 41 evaluated meshes and 36,968 triangles. Its eight placement requests include an oriented face center, two measured sectors, a crease, a dependent anchor and a two-ended span. The activity log records the model's proposal, the exact anchors Rust bound, and both endpoint coordinates when applicable.
