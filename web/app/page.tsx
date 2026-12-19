"use client";

import { Activity, ArrowDownRight, ArrowUpRight, Box, Braces, Check, ChevronDown, CircleDot, Copy, Crosshair, Focus, Grid2X2, Layers3, ListTree, Play, Radio, ScanLine, Square, Terminal, Triangle, Waypoints } from "lucide-react";
import { useEffect, useState } from "react";
import { Viewport } from "./viewport";
import type { EventEntry, Vec, Workspace } from "./types";

const number = new Intl.NumberFormat("en-US");
const clock = new Intl.DateTimeFormat("en-GB",{hour:"2-digit",minute:"2-digit",second:"2-digit",hour12:false});
const phases: Record<string,string> = {sync:"Reading Blender",inference:"Planning with XYZ",solve:"Projecting constraints",commit:"Verifying in Blender",render:"Rendering in Blender",idle:"Standing by"};
const colors: Record<string,string> = {scene:"cyan",model:"violet",design:"violet",grounded:"cyan",solver:"amber",committed:"green",rejected:"red",connection:"gray",run:"cyan",inspect:"cyan",blender:"amber"};
const example = "Add a teal cylinder called Collar to the top of the Cube, 0.8 units wide and 0.35 units tall.";
const xyz = (p: Vec) => p.map(v=>v.toFixed(4));
const metric = (value?: number) => value === undefined ? "—" : number.format(value);

function Indicator({ live, children }: { live: boolean; children: React.ReactNode }) {
  return <span className={live ? "indicator online" : "indicator"}><i />{children}</span>;
}

function Entry({ entry }: { entry: EventEntry }) {
  return <details className="entry">
    <summary>
      <time>{clock.format(entry.time)}</time>
      <span className={`event-type ${colors[entry.kind] ?? "gray"}`}>{entry.kind}</span>
      <span className="entry-message">{entry.message}</span>
      {entry.data && <ChevronDown size={13} className="disclosure" />}
    </summary>
    {entry.data && <pre>{JSON.stringify(entry.data,null,2)}</pre>}
  </details>;
}

export default function Workbench() {
  const [state,setState] = useState<Workspace | null>(null);
  const [stream,setStream] = useState(false);
  const [layers,setLayers] = useState({mesh:true,cells:true,anchors:true});
  const [view,setView] = useState<"perspective"|"top"|"front">("perspective");
  const [frame,setFrame] = useState(0);
  const [selected,setSelected] = useState("");
  const [prompt,setPrompt] = useState("");
  const [precision,setPrecision] = useState("0.0001");
  const [maxSteps,setMaxSteps] = useState("20");
  const [mode,setMode] = useState("studio");
  const [copied,setCopied] = useState(false);
  const [actionError,setActionError] = useState("");
  const [pending,setPending] = useState(false);
  const [filter,setFilter] = useState("all");

  useEffect(() => {
    const source = new EventSource("/engine/events");
    source.onerror = () => setStream(false);
    source.addEventListener("workspace",(response: MessageEvent<string>) => {
      try {
        const next = JSON.parse(response.data) as Omit<Workspace,"world"> & { world?: Workspace["world"]; reset: boolean };
        setState(current => ({
          ...next, world: next.world === undefined ? current?.world ?? null : next.world,
          events: next.reset ? next.events : [...(current?.events ?? []),...next.events].slice(-100),
        }));
        setStream(true);
      } catch { setStream(false); }
    });
    return () => source.close();
  }, []);

  async function send(action: "run" | "stop") {
    setPending(true);
    setActionError("");
    try {
      const response = await fetch(`/engine/${action}`,{
        method:"POST",headers:{"Content-Type":"application/json","x-kefdomain-request":"web"},
        body: action === "run" ? JSON.stringify({prompt,precision:Number(precision),max_steps:Number(maxSteps),studio:mode==="studio",native:mode==="native"}) : undefined,
      });
      if (!response.ok) {
        const detail = await response.json().catch(()=>null);
        throw new Error(detail?.error ?? `Rust engine returned HTTP ${response.status}`);
      }
    } catch(error) {
      setActionError(error instanceof Error ? error.message : "Engine request failed");
    } finally { setPending(false); }
  }

  const world = state?.world ?? null;
  const job = state?.job;
  const anchor = world?.anchors.find(a=>a.id === selected) ?? world?.anchors.find(a=>a.feature === "surface") ?? world?.anchors[0] ?? null;
  const running = job?.status === "running";
  const connection = stream && Boolean(state?.blender.online);
  const model = stream ? state?.model : null;
  const latestSolver = state?.events.findLast(e => e.kind === "solver");
  const events = state?.events.filter(e=>filter==="all" || ["grounded","solver","rejected","committed"].includes(e.kind)).slice().reverse() ?? [];
  const depthMax = Math.max(1,...(world?.survey.depths ?? []));
  const depths = world?.survey.depths.map((count,depth)=>({count,depth})).filter(d=>d.count > 0) ?? [];

  return <div className="workbench">
    <header className="topbar">
      <div className="brand"><div className="brand-mark"><Box size={22} strokeWidth={1.7} /><i /></div><span>KefDomain<small>SPATIAL WORKBENCH</small></span></div>
      <div className="connection-strip">
        <Indicator live={connection}>Blender MCP</Indicator>
        <Indicator live={Boolean(model)}>{model ?? "Local model"}</Indicator>
        <Indicator live={stream}>Rust engine</Indicator>
      </div>
    </header>

    <main>
      <section className="workspace-heading">
        <div><div className="breadcrumb"><span>Workspace</span><ArrowDownRight size={12} /> <span>Adaptive XYZ</span></div><h1>Scene workbench</h1></div>
        <div className="revision"><Radio size={16} /><div><strong>{stream ? (world ? `Revision ${String(world.revision).padStart(3,"0")}` : "Awaiting scene") : "Engine disconnected"}</strong><small>{world?.scene ?? "Blender scene"} {world && !connection ? " · Last capture" : ""}</small></div></div>
      </section>

      <section className="metrics" aria-label="Spatial statistics">
        <div><Box size={17} /><span>Mesh objects<strong>{metric(world?.objects.length)}</strong></span></div>
        <div><Triangle size={17} /><span>Evaluated triangles<strong>{metric(world?.triangles)}</strong></span></div>
        <div><Crosshair size={17} /><span>Measured anchors<strong>{metric(world?.anchor_count)}</strong></span></div>
        <div><Grid2X2 size={17} /><span>Adaptive leaves<strong>{metric(world?.survey.cell_count)}</strong></span></div>
      </section>

      <div className="workspace-grid">
        <section className="panel view-panel" aria-label="Scene viewport">
          <div className="panel-head"><h2><ScanLine size={17} /> Scene viewport</h2><div className="view-actions">
            <select aria-label="Camera view" value={view} onChange={e=>setView(e.target.value as typeof view)}>
              <option value="perspective">Perspective</option><option value="top">Top</option><option value="front">Front</option>
            </select>
            <button className="icon-control" title="Frame scene" aria-label="Frame scene" onClick={()=>setFrame(value=>value+1)}><Focus size={17} /></button>
          </div></div>
          <div className="stage">
            <Viewport world={world} view={view} frame={frame} layers={layers} selection={anchor} />
            <div className="stage-label"><i />{connection ? "Live scene" : world ? "Last indexed scene" : "Waiting for Blender"}</div>
            {!world && <div className="empty-stage"><Box size={36} strokeWidth={1.2} /><strong>No scene capture</strong><span>{state?.blender.error ?? "The viewport will update when the Rust engine receives geometry."}</span></div>}
            <div className="gizmo" aria-label="Blender world axis colors"><span>Z</span><span>Y</span><span>X</span></div>
            <div className="layer-switcher" aria-label="Viewport overlays">
              <button aria-pressed={layers.mesh} onClick={()=>setLayers({...layers,mesh:!layers.mesh})}><Box size={14} /> Mesh</button>
              <button aria-pressed={layers.cells} onClick={()=>setLayers({...layers,cells:!layers.cells})}><Layers3 size={14} /> Cells</button>
              <button aria-pressed={layers.anchors} onClick={()=>setLayers({...layers,anchors:!layers.anchors})}><Crosshair size={14} /> Anchors</button>
            </div>
          </div>
          <footer className="stage-foot"><span>World space <i /> Z up</span><span>Drag to orbit <i /> Scroll to zoom</span></footer>
        </section>

        <aside className="panel inspect-panel">
          <div className="panel-head"><h2><Crosshair size={17} /> Spatial inspector</h2><span className="subtitle">World units</span></div>
          <div className="inspect-body">
            <label className="label" htmlFor="anchor">Measured anchor</label>
            <select id="anchor" className="anchor-select" value={anchor?.id ?? ""} disabled={!anchor} onChange={e=>setSelected(e.target.value)}>
              {!anchor && <option value="">Awaiting geometry</option>}
              {world?.anchors.map(a=><option key={a.id} value={a.id}>{a.label}</option>)}
            </select>
            <div className="coordinate-title"><span>Position</span><span>{anchor?.feature ?? "—"}</span></div>
            <div className="coordinate-grid">{["X","Y","Z"].map((axis,i)=><div key={axis}><i>{axis}</i><strong>{anchor ? xyz(anchor.point)[i] : "—"}</strong></div>)}</div>
            <div className="normal"><span>Surface normal</span><code>{anchor && anchor.object !== null ? xyz(anchor.normal).join("  /  ") : "—"}</code></div>
            <div className="inspection-rule" />
            <div className="subsection-title"><h3>Refinement depths</h3><span>{depths.length ? `${depths.length} levels` : "—"}</span></div>
            <div className="depth-chart" aria-label="Surface leaf counts by depth">
              {depths.length ? depths.map(d=><div className="bar-column" key={d.depth}><div className="bar-rail"><div title={`Depth ${d.depth}: ${d.count} leaves`} style={{height:`${Math.max(5,d.count/depthMax*100)}%`}} /></div><span>{d.depth}</span></div>)
                : <p>Depth distribution appears after the first capture.</p>}
            </div>
            <div className="survey-result"><span><i className="status-dot teal" /> Within survey tolerance</span><strong>{metric(world?.survey.satisfied)}</strong></div>
            <div className="survey-result"><span><i className="status-dot amber" /> Resolution pending</span><strong>{metric(world?.survey.unresolved)}</strong></div>
          </div>
        </aside>

        <section className="panel briefing">
          <div className="panel-head"><h2><Waypoints size={17} /> Construction brief</h2><span className="subtitle">{model ?? "Model offline"}</span></div>
          <form onSubmit={e=>{e.preventDefault(); void send("run");}}>
            <label className="sr-only" htmlFor="brief">What should Blender build?</label>
            <textarea id="brief" value={prompt} onChange={e=>setPrompt(e.target.value)} placeholder="Describe a part or assembly to build in Blender…" maxLength={4000} rows={3} />
            {!prompt && <button type="button" className="example" onClick={()=>setPrompt(example)}>Use an example <ArrowUpRight size={13} /></button>}
            <div className="form-bottom">
              <label>Precision<select value={precision} onChange={e=>setPrecision(e.target.value)}>
                <option value="0.001">0.001</option><option value="0.0001">0.0001</option><option value="0.00001">0.00001</option><option value="0.000001">0.000001</option>
              </select></label>
              <label>Mode<select value={mode} onChange={e=>setMode(e.target.value)}><option value="construction">Construction</option><option value="studio">Scene studio</option><option value="native">Native Blender</option></select></label>
              <label>Max steps<input type="number" min={1} max={40} value={maxSteps} onChange={e=>setMaxSteps(e.target.value)} required /></label>
              {running ? <button type="button" className="run-button stop-button" disabled={pending} onClick={()=>void send("stop")}><Square size={14} /> Stop run</button>
                : <button className="run-button" type="submit" disabled={pending || !prompt.trim() || !connection || !model}><Play size={15} fill="currentColor" /> Run build</button>}
            </div>
            {mode==="native" && <p className="job-line">Runs local AI-generated Python with your account permissions. Use trusted briefs. Requires -NativeArt.</p>}
            {actionError && <p role="alert" className="form-error">{actionError}</p>}
            {job && <p role="status" className={`job-line ${job.status}`}><CircleDot size={14} />{running ? `${phases[job.phase] ?? job.phase} · Step ${job.steps} · ${job.changes} verified edits` : job.result}</p>}
            {job?.stages?.length ? <ol className="stages" aria-label="Construction stages">{job.stages.map((stage,i)=>
              <li key={stage.name} className={i < job.changes ? "verified" : i === job.changes && running ? "current" : ""} title={stage.task}>
                {i < job.changes ? <Check size={13} /> : <CircleDot size={13} />}{stage.name}
              </li>)}</ol> : null}
          </form>
        </section>

        <section className="panel solver-panel">
          <div className="panel-head"><h2><Braces size={17} /> Constraint solver</h2><span className="subtitle">PBD §3.3</span></div>
          <div className="solver-body">
            <p className="equation" aria-label="position change equals negative inverse-mass weighted constraint gradient">Δpᵢ = −s wᵢ ∇ᵢC</p>
            <div className="solver-row"><span>Placement residual</span><code>{typeof latestSolver?.data?.residual === "number" ? latestSolver.data.residual.toExponential(2) : "—"}</code></div>
            <div className="solver-row"><span>Local sampling bound</span><code>{typeof latestSolver?.data?.radius_bound === "number" ? latestSolver.data.radius_bound.toExponential(2) : "—"}</code></div>
            <a href="https://matthias-research.github.io/pages/publications/posBasedDyn.pdf#page=4" target="_blank" rel="noreferrer">Position Based Dynamics <ArrowUpRight size={13} /></a>
          </div>
        </section>

        <section className="panel activity-panel">
          <div className="panel-head"><h2><Terminal size={17} /> Activity log</h2><div className="view-actions"><span className="log-status"><Activity size={14} /> {stream ? "Streaming" : "Disconnected"}</span>
            <button type="button" disabled={!events.length} onClick={()=>{
              const text = events.map(entry=>`${clock.format(entry.time)}  [${entry.kind}] ${entry.message}${entry.data ? `\n${JSON.stringify(entry.data,null,2)}` : ""}`).join("\n\n");
              void navigator.clipboard.writeText(text).then(()=>{ setCopied(true); window.setTimeout(()=>setCopied(false),1800); });
            }}>{copied ? <Check size={14} /> : <Copy size={14} />} {copied ? "Copied" : "Copy log"}</button>
            <select aria-label="Filter activity" value={filter} onChange={e=>setFilter(e.target.value)}><option value="all">All events</option><option value="solver">Construction</option></select>
          </div></div>
          <div className="event-list">{events.length ? events.map(entry=><Entry entry={entry} key={entry.sequence} />) : <p className="no-events"><ListTree size={17} /> {filter === "all" ? "The engine has not reported any activity yet." : "No construction events yet."}</p>}</div>
        </section>
      </div>
    </main>
  </div>;
}
