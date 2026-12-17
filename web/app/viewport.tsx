"use client";

import { useEffect, useRef, useState } from "react";
import * as T from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import type { Anchor, Bounds, World } from "./types";

type View = "perspective" | "top" | "front";
type Props = { world: World | null; layers: { mesh: boolean; cells: boolean; anchors: boolean }; selection: Anchor | null; view: View; frame: number };
type Canvas = {
  camera: T.PerspectiveCamera;
  controls: OrbitControls;
  layers: { mesh: T.Group; cells: T.Group; anchors: T.Group; selection: T.Group };
};

function clear(group: T.Object3D) {
  for (const child of [...group.children]) {
    child.traverse(node => {
      if (node instanceof T.Mesh || node instanceof T.Line || node instanceof T.Points) {
        node.geometry.dispose();
        for (const material of Array.isArray(node.material) ? node.material : [node.material]) material.dispose();
      }
    });
    group.remove(child);
  }
}

function frameScene(canvas: Canvas, bounds: Bounds | undefined, view: View) {
  const low = bounds ? new T.Vector3(...bounds.min) : new T.Vector3(-3, -3, -1);
  const high = bounds ? new T.Vector3(...bounds.max) : new T.Vector3(3, 3, 2);
  const center = low.clone().add(high).multiplyScalar(0.5);
  const extent = Math.max(low.distanceTo(high), 0.1);
  const direction = view === "top" ? new T.Vector3(0, -0.0001, 1)
    : view === "front" ? new T.Vector3(0, -1, 0)
    : new T.Vector3(0.95, -1.45, 1.02);
  canvas.camera.far = Math.max(1000, extent * 20);
  canvas.camera.near = Math.min(0.01, extent / 10_000);
  canvas.camera.updateProjectionMatrix();
  canvas.camera.position.copy(center).addScaledVector(direction.normalize(), extent * 1.27);
  canvas.controls.target.copy(center);
  canvas.controls.update();
}

export function Viewport({ world, layers, selection, view, frame }: Props) {
  const host = useRef<HTMLDivElement>(null);
  const canvas = useRef<Canvas | null>(null);
  const lastBounds = useRef<Bounds | undefined>(undefined);
  const framedScene = useRef<string | null>(null);
  const [fallback, setFallback] = useState(false);

  useEffect(() => {
    const surface = host.current;
    if (!surface) return;
    let renderer: T.WebGLRenderer;
    try { renderer = new T.WebGLRenderer({ antialias: true, alpha: true }); }
    catch { setFallback(true); return; }
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    renderer.setClearColor(0x0b141d, 1);
    surface.append(renderer.domElement);
    renderer.domElement.setAttribute("aria-label", "Live 3D view of indexed Blender geometry");
    const scene = new T.Scene();
    const camera = new T.PerspectiveCamera(42, 1, 0.01, 1000);
    camera.up.set(0, 0, 1);
    const controls = new OrbitControls(camera, renderer.domElement);
    controls.enableDamping = true;
    controls.dampingFactor = 0.18;
    const grid = new T.GridHelper(100, 100, 0x36505f, 0x1b303c);
    grid.rotation.x = Math.PI / 2;
    const axis = new T.BufferGeometry().setAttribute("position", new T.Float32BufferAttribute([-50,0,0, 50,0,0, 0,-50,0, 0,50,0],3))
      .setAttribute("color",new T.Float32BufferAttribute([0.55,0.22,0.20, 0.55,0.22,0.20, 0.24,0.46,0.36, 0.24,0.46,0.36],3));
    scene.add(grid,new T.LineSegments(axis,new T.LineBasicMaterial({ vertexColors:true,transparent:true,opacity:0.75 })));
    scene.add(new T.HemisphereLight(0xc6e1ff,0x243b43,2.3));
    const light = new T.DirectionalLight(0xe2f1ff,2);
    light.position.set(3,-5,7);
    scene.add(light);
    const groups = { mesh: new T.Group(), cells: new T.Group(), anchors: new T.Group(), selection: new T.Group() };
    scene.add(...Object.values(groups));
    canvas.current = { camera, controls, layers: groups };
    const resize = new ResizeObserver(() => {
      camera.aspect = surface.clientWidth / Math.max(1,surface.clientHeight);
      camera.updateProjectionMatrix();
      renderer.setSize(surface.clientWidth,surface.clientHeight);
    });
    resize.observe(surface);
    renderer.setAnimationLoop(() => { controls.update(); renderer.render(scene,camera); });
    return () => {
      resize.disconnect();
      renderer.setAnimationLoop(null);
      controls.dispose();
      clear(scene);
      renderer.dispose();
      renderer.domElement.remove();
      canvas.current = null;
      framedScene.current = null;
    };
  }, []);

  useEffect(() => {
    const active = canvas.current;
    if (!active) return;
    const { mesh, cells, anchors } = active.layers;
    clear(mesh);
    clear(cells);
    clear(anchors);
    if (!world) return;
    world.preview.forEach((object, i) => {
      if (!object.positions.length) return;
      const geometry = new T.BufferGeometry();
      geometry.setAttribute("position", new T.Float32BufferAttribute(object.positions.flat(),3));
      geometry.computeVertexNormals();
      const shades = [0x70a2a9,0x8a99b7,0x718b83,0xa68d76,0x9a83a4];
      mesh.add(new T.Mesh(geometry,new T.MeshStandardMaterial({
        color:object.color ? new T.Color().setRGB(object.color[0],object.color[1],object.color[2]) : shades[i%shades.length],
        side:T.DoubleSide,metalness:0.16,roughness:0.54,
        polygonOffset:true,polygonOffsetFactor:1,polygonOffsetUnits:1,
      })));
      mesh.add(new T.LineSegments(new T.EdgesGeometry(geometry,24),new T.LineBasicMaterial({color:0xa9dfe0,transparent:true,opacity:0.46})));
    });
    const batch = [[],[]] as number[][];
    for (const cell of world.survey.cells) {
      const [x,y,z] = cell.center;
      const h = cell.size / 2;
      const cube = Array.from({length:8},(_,i)=>[x+(i&1?h:-h),y+(i&2?h:-h),z+(i&4?h:-h)]);
      for (let v=0;v<8;v++) for (const bit of [1,2,4]) {
        if (!(v & bit)) batch[Number(cell.detail)].push(...cube[v],...cube[v+bit]);
      }
    }
    batch.forEach((positions, i) => {
      cells.add(new T.LineSegments(new T.BufferGeometry().setAttribute("position",new T.Float32BufferAttribute(positions,3)),
        new T.LineBasicMaterial({color:i ? 0xf4ad6e : 0x70c9cb,transparent:true,opacity:i ? 0.5 : 0.25})));
    });
    const points = world.anchors.filter(a=>a.feature === "surface");
    anchors.add(new T.Points(new T.BufferGeometry().setAttribute("position",new T.Float32BufferAttribute(points.flatMap(a=>a.point),3)),
      new T.PointsMaterial({color:0xf2ae70,size:5,sizeAttenuation:false,depthTest:false})));
    lastBounds.current = world.bounds;
    if (world.scene !== framedScene.current) {
      frameScene(active,world.bounds,view);
      framedScene.current = world.scene;
    }
    // Workspace messages can change while the geometry revision stays the same.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [world]);

  useEffect(() => {
    const active = canvas.current;
    if (active) frameScene(active,lastBounds.current,view);
  }, [view,frame]);

  useEffect(() => {
    const active = canvas.current;
    if (active) {
      active.layers.mesh.visible = layers.mesh;
      active.layers.cells.visible = layers.cells;
      active.layers.anchors.visible = layers.anchors;
    }
  }, [layers]);

  useEffect(() => {
    const active = canvas.current;
    if (!active) return;
    clear(active.layers.selection);
    if (selection) {
      const point = new T.Vector3(...selection.point);
      const length = world ? new T.Vector3(...world.bounds.max).distanceTo(new T.Vector3(...world.bounds.min)) * 0.13 : 1;
      const arrow = new T.ArrowHelper(new T.Vector3(...selection.normal),point,Math.max(0.15,length),0xffbd82);
      for (const child of [arrow.line, arrow.cone]) {
        for (const material of Array.isArray(child.material) ? child.material : [child.material]) material.depthTest = false;
        child.renderOrder = 4;
      }
      active.layers.selection.add(arrow);
    }
  }, [selection,world]);

  return <div className="canvas" ref={host}>{fallback && <div className="canvas-fallback">WebGL is unavailable. Spatial measurements are still live in the inspector.</div>}</div>;
}
