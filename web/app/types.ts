export type Vec = [number, number, number];
export type Anchor = { id: string; object: number | null; label: string; normal: Vec; point: Vec; feature: string };
export type Cell = { center: Vec; size: number; depth: number; detail: boolean; error_bound: number; tolerance: number };
export type Bounds = { min: Vec; max: Vec };
export type World = {
  revision: number; scene: string; bounds: Bounds; triangles: number; anchor_count: number;
  objects: {name: string; bounds: Bounds; sharp_edges: number; triangles: number}[];
  anchors: Anchor[]; preview: { name: string; positions: Vec[]; color: [number,number,number,number] | null }[];
  survey: { cells: Cell[]; cell_count: number; visited: number; satisfied: number; unresolved: number; depths: number[] };
};
export type EventEntry = {
  sequence: number; time: number; kind: string; message: string;
  data: Record<string, unknown> | null;
};
export type Workspace = {
  blender: { online: boolean; error: string | null }; model: string | null;
  job: { prompt: string; status: string; phase: string; steps: number; changes: number; result: string; stages: {name:string; task:string}[] } | null;
  events: EventEntry[]; world: World | null;
};
