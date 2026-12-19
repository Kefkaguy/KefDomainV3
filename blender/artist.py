"""Executed only in a fresh background Blender process."""
from pathlib import Path
import ast
import sys
import traceback
from mathutils import Euler, Matrix, Quaternion
import bmesh
import random
from math import *

folder = Path(sys.argv[-1])
spatial = json.loads((folder.parent / "spatial.json").read_text(encoding="utf8"))
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.samples = 12
scene.cycles.use_denoising = True
scene.render.resolution_x = 800
scene.render.resolution_y = 800
scene.render.resolution_percentage = 100
scene.world = bpy.data.worlds.new("World")
scene.world.use_nodes = True


def material(name, rgb, roughness=0.5, metallic=0):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    mat.diffuse_color = (*rgb[:3], 1)
    inputs = mat.node_tree.nodes.get("Principled BSDF").inputs
    inputs["Base Color"].default_value = mat.diffuse_color
    inputs["Roughness"].default_value = roughness
    inputs["Metallic"].default_value = metallic
    return mat


def solid(name, center, size, mat, bevel=0, rotation=(0, 0, 0), sides=0):
    if sides:
        bpy.ops.mesh.primitive_cylinder_add(vertices=sides, radius=0.5, depth=1)
    else:
        bpy.ops.mesh.primitive_cube_add(size=1)
    obj = bpy.context.object
    obj.name = name
    obj.location = center
    obj.rotation_euler = rotation
    obj.data.transform(Matrix.Diagonal((*size, 1)))
    obj.data.materials.append(mat)
    if bevel:
        modifier = obj.modifiers.new("Edge", "BEVEL")
        modifier.width = bevel
        modifier.segments = 2
    return obj


def beam(name, a, b, width, depth, mat, bevel=0, sides=0):
    a, b = Vector(a), Vector(b)
    if (b - a).length < 1e-6:
        raise ValueError(f"beam {name} has identical endpoints {tuple(a)}")
    obj = solid(name, (a+b)/2, (width, depth, (b-a).length), mat, bevel, sides=sides)
    obj.rotation_euler = (b-a).to_track_quat("Z", "Y").to_euler()
    return obj


def area(position, target, power, size, rgb):
    light = bpy.data.lights.new("Area", "AREA")
    if isinstance(size, (list, tuple)):
        light.shape = "RECTANGLE"
        light.size_y = size[1]
        size = size[0]
    light.energy, light.size, light.color = power, size, rgb[:3]
    obj = bpy.data.objects.new(light.name, light)
    scene.collection.objects.link(obj)
    obj.location = position
    obj.rotation_euler = (Vector(target)-Vector(position)).to_track_quat("-Z", "Y").to_euler()
    return obj


def frame(direction, lens, margin):
    """Fit evaluated geometry from a model-chosen viewing direction."""
    bpy.context.view_layer.update()
    graph = bpy.context.evaluated_depsgraph_get()
    corners = [inst.matrix_world @ Vector(p) for inst in graph.object_instances
               if inst.object.type in {"MESH", "CURVE", "FONT", "SURFACE", "META"}
               and not inst.object.hide_render for p in inst.object.bound_box]
    if not corners or not Vector(direction).length or margin < 1:
        raise ValueError("frame needs visible geometry, a camera direction and margin >= 1")
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    camera.data.lens = lens
    camera.rotation_euler = (-Vector(direction)).to_track_quat("-Z", "Y").to_euler()
    bpy.context.view_layer.update()
    center = sum(corners, Vector()) / len(corners)
    coords = [component for point in corners for component in center + margin * (point - center)]
    camera.location, _ = camera.camera_fit_coords(graph, coords)


def execute():
    script = folder / "design.py"
    namespace = dict(globals())
    program = ast.parse(script.read_text(encoding="utf8"), filename=str(script))
    # Keep the advertised helper implementations when a model repeats their definitions.
    helpers = {fn.__name__ for fn in (material, solid, beam, area, frame)}
    program.body = [node for node in program.body
                    if not (isinstance(node, ast.FunctionDef) and node.name in helpers)]
    (folder / "executed.py").write_text(ast.unparse(program), encoding="utf8")
    exec(compile(program, str(script), "exec"), namespace)
    if bpy.context.object and bpy.context.object.mode != "OBJECT":
        bpy.ops.object.mode_set(mode="OBJECT")
    bpy.context.view_layer.update()
    direction = spatial["direction"]
    if scene.camera is None:
        frame(direction["view"], direction["lens"], direction["margin"])
    if not any(obj.type == "LIGHT" for obj in scene.objects):
        for source in direction["lights"]:
            area(**source)
    bpy.context.view_layer.update()
    state = capture()
    if not state["objects"]:
        raise ValueError("No triangles survived. Avoid clearing meshes or writing empty bmesh instances to existing geometry.")
    if scene.camera is None:
        raise ValueError("Missing camera after framing")
    (folder / "geometry.json").write_text(json.dumps(state, allow_nan=False), encoding="utf8")
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = str(folder / "preview.png")
    bpy.ops.render.render(write_still=True)
    bpy.ops.wm.save_as_mainfile(filepath=str(folder / "scene.blend"))


try:
    execute()
except Exception:
    (folder / "error.txt").write_text(traceback.format_exc(), encoding="utf8")
    raise
