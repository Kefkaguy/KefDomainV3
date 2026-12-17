import hashlib
import json
import math
import bpy
from mathutils import Vector

MAX_TRIANGLES = 400_000


def center_rays(mesh, obj, transform):
    axis = obj.get("kefdomain_normal")
    rotation = Vector((0, 0, 1)).rotation_difference(Vector(axis)) if axis else None
    inverse = rotation.inverted() if rotation else None
    vertices = (inverse @ v.co for v in mesh.vertices) if inverse else (v.co for v in mesh.vertices)
    minimum = [math.inf] * 3
    maximum = [-math.inf] * 3
    for vertex in vertices:
        for axis in range(3):
            minimum[axis] = min(minimum[axis], vertex[axis])
            maximum[axis] = max(maximum[axis], vertex[axis])
    center = Vector([(a + b) / 2 for a, b in zip(minimum, maximum)])
    reach = max(maximum[i] - minimum[i] for i in range(3))
    rays = []
    for axis in range(3):
        for sign in (1, -1):
            outside = center.copy()
            outside[axis] += sign * reach
            local_origin = rotation @ outside if rotation else outside
            local_center = rotation @ center if rotation else center
            start, end = transform @ local_origin, transform @ local_center
            rays.append([list(start), list((end-start).normalized())])
    return rays


def capture():
    graph = bpy.context.evaluated_depsgraph_get()
    scene = bpy.context.scene
    objects = []
    triangles = 0
    for instance in graph.object_instances:
        obj = instance.object
        if obj.type not in {"MESH", "CURVE", "SURFACE", "FONT", "META", "CURVES"}:
            continue
        evaluated = instance.instance_object if instance.is_instance else obj
        transform = instance.matrix_world.copy()
        reverse = transform.to_3x3().determinant() < 0
        mesh = evaluated.to_mesh()
        if mesh is None:
            raise RuntimeError(f"Could not evaluate {obj.name}")
        try:
            mesh.calc_loop_triangles()
            triangles += len(mesh.loop_triangles)
            if triangles > MAX_TRIANGLES:
                raise RuntimeError(f"Scene exceeds {MAX_TRIANGLES:,} evaluated triangles")
            if not mesh.loop_triangles:
                continue
            if instance.is_instance:
                suffix = ".".join(str(i) for i in instance.persistent_id if i != 2147483647)
                name = f"{instance.parent.name}/{evaluated.name} [{suffix}]"
            else:
                name = obj.name
            color = evaluated.active_material.diffuse_color if evaluated.active_material else None
            objects.append({
                "name": name,
                "vertices": [list(transform @ vertex.co) for vertex in mesh.vertices],
                "faces": [list(reversed(t.vertices)) if reverse else list(t.vertices) for t in mesh.loop_triangles],
                "color": list(color) if color is not None else None,
                "center_rays": center_rays(mesh, evaluated, transform),
            })
        finally:
            evaluated.to_mesh_clear()
    objects.sort(key=lambda m: m["name"])
    state = {"name": scene.name, "objects": objects}
    digest = json.dumps([bpy.data.filepath, state], separators=(",", ":"), allow_nan=False)
    state["digest"] = hashlib.sha256(digest.encode()).hexdigest()
    return state


def build(payload, initial):
    if initial["digest"] != payload["expected"]:
        return {"stale": True, "scene": initial}
    geometry = payload["geometry"]
    mesh = bpy.data.meshes.new(payload["name"])
    obj = None
    material = None
    try:
        mesh.from_pydata(geometry["vertices"], [], geometry["faces"])
        if mesh.validate(verbose=False):
            raise RuntimeError("Blender altered the submitted topology")
        mesh.update()
        obj = bpy.data.objects.new(payload["name"], mesh)
        obj["kefdomain_operation"] = payload["operation"]
        obj["kefdomain_normal"] = payload["normal"]
        material = bpy.data.materials.new(obj.name)
        material.diffuse_color = payload["color"]
        material.use_nodes = True
        shader = next(node for node in material.node_tree.nodes if node.type == "BSDF_PRINCIPLED")
        shader.inputs["Base Color"].default_value = payload["color"]
        mesh.materials.append(material)
        bpy.context.scene.collection.objects.link(obj)
        bpy.context.view_layer.update()
        if len(mesh.vertices) != len(geometry["vertices"]):
            raise RuntimeError("Blender changed the number of construction vertices")
        deviation = max(
            math.dist(vertex.co, expected)
            for vertex, expected in zip(mesh.vertices, geometry["vertices"])
        )
        if deviation + payload["residual"] > payload["precision"]:
            raise RuntimeError(f"Blender round trip exceeded tolerance ({deviation:.8g})")
        return {"name": obj.name, "deviation": deviation, "scene": capture()}
    except Exception:
        if obj is not None:
            bpy.data.objects.remove(obj, do_unlink=True)
        bpy.data.meshes.remove(mesh)
        if material is not None:
            bpy.data.materials.remove(material)
        raise


def export_scene(payload):
    state = capture()
    if payload["kind"] == "build":
        return build(payload, state)
    if payload.get("known") == state["digest"]:
        return {"unchanged": True}
    return {"scene": state}
