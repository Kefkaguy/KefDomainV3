import hashlib
import json
import math
import bpy

MAX_TRIANGLES = 400_000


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
