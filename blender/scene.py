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
        if payload.get("color") is not None or payload.get("finish") is not None:
            material = bpy.data.materials.new(obj.name)
            set_material(material, payload.get("color"), payload.get("finish"))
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
        if payload.get("modifiers"):
            evaluated = finish_mesh(obj, payload)
            obj.data = evaluated
            obj.modifiers.clear()
            bpy.data.meshes.remove(mesh)
            mesh = evaluated
        center = sum((Vector(corner) for corner in obj.bound_box), Vector()) / 8.0
        for vertex in mesh.vertices:
            vertex.co -= center
        mesh.update()
        obj.location = center
        bpy.context.view_layer.update()
        return {"name": obj.name, "deviation": deviation, "scene": capture()}
    except Exception:
        if obj is not None:
            bpy.data.objects.remove(obj, do_unlink=True)
        bpy.data.meshes.remove(mesh)
        if material is not None:
            bpy.data.materials.remove(material)
        raise


def finish_mesh(obj, payload):
    for spec in payload["modifiers"]:
        kind = spec["kind"]
        if kind == "bevel":
            mod = obj.modifiers.new("KefDomain Bevel", "BEVEL")
            mod.width, mod.segments = spec["width"], spec["segments"]
        elif kind == "subdivision":
            mod = obj.modifiers.new("KefDomain Subdivision", "SUBSURF")
            mod.levels = spec["levels"]
            mod.subdivision_type = "CATMULL_CLARK" if spec["smooth"] else "SIMPLE"
        elif kind == "boolean":
            operand = bpy.context.scene.objects.get(spec["operand"])
            if operand is None or operand.type != "MESH" or operand == obj:
                raise ValueError("Boolean operand is unavailable")
            mod = obj.modifiers.new("KefDomain Boolean", "BOOLEAN")
            mod.object = operand
            mod.operation = spec["operation"].upper()
            mod.solver = "EXACT"
        else:
            raise ValueError(f"Unsupported modifier {kind}")

    view = bpy.context.view_layer
    view.update()
    graph = bpy.context.evaluated_depsgraph_get()
    evaluated = bpy.data.meshes.new_from_object(obj.evaluated_get(graph), depsgraph=graph)
    try:
        if not evaluated.polygons or evaluated.validate():
            raise ValueError("The modifier stack produced invalid or empty topology")
        evaluated.calc_loop_triangles()
        if len(evaluated.loop_triangles) > MAX_TRIANGLES:
            raise ValueError("Evaluated modifier geometry exceeds the triangle budget")
        n = Vector(payload["normal"])
        start = Vector(payload["anchor_point"])
        projections = [(v.co-start).dot(n) for v in evaluated.vertices]
        tolerance = payload["precision"]
        if abs(min(projections)-payload["clearance"]) > tolerance:
            raise ValueError("The modifier stack changed the measured support plane")
        if payload.get("span_end") is not None:
            length = (Vector(payload["span_end"])-start).dot(n)
            if abs(max(projections)-(length-payload["clearance"])) > tolerance:
                raise ValueError("The modifier stack moved the measured span endpoint")
        return evaluated
    except Exception:
        bpy.data.meshes.remove(evaluated)
        raise


def set_material(material, color, finish):
    material.use_nodes = True
    tree = material.node_tree
    shader = next(node for node in tree.nodes if node.type == "BSDF_PRINCIPLED")
    if color is not None:
        material.diffuse_color = color
        shader.inputs["Base Color"].default_value = color
    if not finish:
        return
    channels = {
        "roughness": "Roughness", "metallic": "Metallic", "emission": "Emission Strength",
        "transmission": "Transmission Weight", "coat": "Coat Weight",
        "subsurface": "Subsurface Weight", "ior": "IOR", "alpha": "Alpha",
    }
    for key, socket in channels.items():
        if finish.get(key) is not None:
            shader.inputs[socket].default_value = finish[key]
    shader.inputs["Emission Color"].default_value = shader.inputs["Base Color"].default_value
    if texture := finish.get("texture"):
        noise = tree.nodes.new("ShaderNodeTexNoise")
        noise.inputs["Scale"].default_value = texture["scale"]
        local = tree.nodes.new("ShaderNodeTexCoord")
        tree.links.new(local.outputs["Generated"], noise.inputs["Vector"])
        if texture["roughness_variation"] > 0:
            ramp = tree.nodes.new("ShaderNodeMapRange")
            ramp.inputs["To Min"].default_value = max(0, finish["roughness"] - texture["roughness_variation"])
            ramp.inputs["To Max"].default_value = min(1, finish["roughness"] + texture["roughness_variation"])
            tree.links.new(noise.outputs["Fac"], ramp.inputs["Value"])
            tree.links.new(ramp.outputs["Result"], shader.inputs["Roughness"])
        if texture["bump"] > 0:
            bump = tree.nodes.new("ShaderNodeBump")
            bump.inputs["Strength"].default_value = texture["bump"]
            tree.links.new(noise.outputs["Fac"], bump.inputs["Height"])
            tree.links.new(bump.outputs["Normal"], shader.inputs["Normal"])
        if secondary := texture.get("secondary_color"):
            mix = tree.nodes.new("ShaderNodeMixRGB")
            mix.inputs[1].default_value = shader.inputs["Base Color"].default_value
            srgb = [int(secondary[i:i+2], 16) / 255 for i in (1, 3, 5)]
            mix.inputs[2].default_value = [x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in srgb] + [1]
            tree.links.new(noise.outputs["Fac"], mix.inputs[0])
            tree.links.new(mix.outputs[0], shader.inputs["Base Color"])


def render_shot(payload):
    from bpy_extras.object_utils import world_to_camera_view
    scene = bpy.context.scene
    shot = payload["shot"]
    focus = scene.objects.get(shot["focus"])
    if focus is None or focus.type != "MESH":
        raise ValueError("Shot requires a measured focus object")
    for obj in list(scene.objects):
        if obj.get("kefdomain_shot"):
            kind = obj.type
            data = obj.data
            bpy.data.objects.remove(obj, do_unlink=True)
            if not data.users:
                (bpy.data.cameras if kind == "CAMERA" else bpy.data.lights).remove(data)
    context = [scene.objects[name] for name in shot["context"] if name != focus.name]
    focus_corners = [focus.matrix_world @ Vector(p) for p in focus.bound_box]
    corners = focus_corners + [obj.matrix_world @ Vector(p) for obj in context for p in obj.bound_box]
    focal_center = sum(focus_corners, Vector()) / len(focus_corners)
    aim = Vector(shot["aim"])
    size = shot["diameter"]

    def direction(spec):
        az, el = map(math.radians, (spec["azimuth"], spec["elevation"]))
        unit = Vector((math.cos(az)*math.cos(el), math.sin(az)*math.cos(el), math.sin(el)))
        return unit

    def link_shot(name, data):
        obj = bpy.data.objects.new(name, data)
        obj["kefdomain_shot"] = True
        scene.collection.objects.link(obj)
        return obj

    camera = link_shot("KefDomain Camera", bpy.data.cameras.new("KefDomain Camera"))
    camera.data.lens = shot["camera"]["lens"]
    camera.data.sensor_width = shot["camera"]["sensor_width"]
    camera.data.sensor_fit = "HORIZONTAL"
    camera.location = Vector(shot["camera"]["position"])
    camera.rotation_euler = (aim-camera.location).to_track_quat("-Z", "Y").to_euler()
    camera.data.clip_start = shot["camera"]["near"]
    camera.data.clip_end = max(size * 500, camera.data.clip_end)
    scene.camera = camera
    for spec in shot["lights"]:
        rgb = spec["color"][:3]
        peak = max(rgb)
        if peak == 0 or spec["power"] == 0:
            continue
        tint = [value / peak for value in rgb]
        luminance = sum(value * weight for value, weight in zip(tint, (.2126, .7152, .0722)))
        data = bpy.data.lights.new("KefDomain Area Light", "AREA")
        light = link_shot(data.name, data)
        distance = size * spec["distance"]
        light.location = focal_center + direction(spec) * distance
        light.rotation_euler = (focal_center-light.location).to_track_quat("-Z", "Y").to_euler()
        # An on-axis Lambertian emitter and diffuse receiver each contribute 1/pi.
        data.energy = spec["power"] * (math.pi * distance)**2 / luminance
        data.size = spec["size"] * size
        data.color = tint

    world = bpy.data.worlds.get("KefDomain Atmosphere") or bpy.data.worlds.new("KefDomain Atmosphere")
    world.use_nodes = True
    scene.world = world
    graph = world.node_tree
    graph.nodes.clear()
    out = graph.nodes.new("ShaderNodeOutputWorld")
    background = graph.nodes.new("ShaderNodeBackground")
    background.inputs["Strength"].default_value = shot["ambient_strength"]
    coordinate = graph.nodes.new("ShaderNodeTexCoord")
    split = graph.nodes.new("ShaderNodeSeparateXYZ")
    graph.links.new(coordinate.outputs["Normal"], split.inputs[0])
    absolute = graph.nodes.new("ShaderNodeMath")
    absolute.operation = "ABSOLUTE"
    graph.links.new(split.outputs["Z"], absolute.inputs[0])
    ramp = graph.nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].color = shot["horizon"]
    ramp.color_ramp.elements[1].color = shot["sky"]
    graph.links.new(absolute.outputs[0], ramp.inputs["Fac"])
    graph.links.new(ramp.outputs["Color"], background.inputs["Color"])
    graph.links.new(background.outputs[0], out.inputs["Surface"])
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 16
    scene.cycles.use_denoising = True
    scene.render.resolution_x = payload["width"]
    scene.render.resolution_y = payload["height"]
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = "PNG"
    scene.render.filepath = payload["image"]
    bpy.context.view_layer.update()
    projection = [world_to_camera_view(scene, camera, p) for p in corners]
    subject = [world_to_camera_view(scene, camera, p) for p in focus_corners]
    bpy.ops.render.render(write_still=True)
    image = bpy.data.images.load(payload["image"], check_existing=False)
    try:
        pixels = image.pixels[:]
        width, height = image.size
        luminance, cropped = [], []
        min_x, max_x = min(p.x for p in subject), max(p.x for p in subject)
        min_y, max_y = min(p.y for p in subject), max(p.y for p in subject)
        for p in range(0, width*height, 13):
            i = p*4
            sample = .2126*pixels[i]+.7152*pixels[i+1]+.0722*pixels[i+2]
            luminance.append(sample)
            if min_x <= (p % width+.5)/width <= max_x and min_y <= (p//width+.5)/height <= max_y:
                cropped.append(sample)
        metrics = {
            "average_luminance": sum(luminance)/len(luminance),
            "dark_fraction": sum(v<0.045 for v in luminance)/len(luminance),
            "bright_fraction": sum(v>0.93 for v in luminance)/len(luminance),
            "subject_crop_luminance": sum(cropped)/len(cropped) if cropped else None,
            "subject_crop_dark_fraction": sum(v<.045 for v in cropped)/len(cropped) if cropped else None,
            "focus_corners_visible": sum(0<=p.x<=1 and 0<=p.y<=1 and p.z>0 for p in projection),
            "focus_screen_bounds": [[min(p.x for p in projection),min(p.y for p in projection)],
                                    [max(p.x for p in projection),max(p.y for p in projection)]],
        }
    finally:
        bpy.data.images.remove(image)
    if payload.get("blend"):
        bpy.ops.wm.save_as_mainfile(filepath=payload["blend"], copy=True)
    return metrics


def restyle(payload, initial):
    if initial["digest"] != payload["expected"]:
        return {"stale": True}
    prepared = []
    try:
        for spec in payload["changes"]:
            obj = bpy.context.scene.objects.get(spec["name"])
            if obj is None or obj.type != "MESH" or obj.get("kefdomain_operation") != spec["operation"] or obj.data.users != 1:
                raise ValueError("Material target does not belong exclusively to the current Studio run")
            mat = bpy.data.materials.new(obj.name + " Reviewed")
            prepared.append((obj, mat, list(obj.data.materials)))
            set_material(mat, spec["color"], spec["finish"])
        for obj, mat, _ in prepared:
            if len(obj.data.materials):
                obj.data.materials[0] = mat
            else:
                obj.data.materials.append(mat)
        return {"scene": capture()}
    except Exception:
        for obj, mat, old in prepared:
            obj.data.materials.clear()
            for old_material in old:
                obj.data.materials.append(old_material)
            if not mat.users:
                bpy.data.materials.remove(mat)
        raise


def verify_append(before, after, expected, precision):
    remaining = {obj["name"]: obj for obj in after["objects"]}
    for obj in before["objects"]:
        if remaining.pop(obj["name"], None) != obj:
            raise ValueError("Appending the collection changed existing geometry")
    if len(remaining) != len(expected):
        raise ValueError("Imported mesh count differs from the reviewed scene")
    # Blender renames objects on collisions. Compare evaluated topology and positions.
    max_error = 0.0
    for source in expected:
        for name, candidate in remaining.items():
            if (candidate["faces"] != source["faces"]
                    or len(candidate["vertices"]) != len(source["vertices"])):
                continue
            error = max(math.dist(a, b) for a, b in zip(source["vertices"], candidate["vertices"]))
            if error <= precision:
                max_error = max(max_error, error)
                del remaining[name]
                break
        else:
            raise ValueError(f"Imported geometry differs from reviewed object {source['name']}")
    return max_error


def export_scene(payload):
    if payload["kind"] == "append_art":
        before = capture()
        if before["digest"] != payload["expected"]:
            return {"stale": True}
        with open(payload["geometry"], encoding="utf8") as source:
            expected = json.load(source)["objects"]
        scene = bpy.context.scene
        with bpy.data.libraries.load(payload["blend"], link=False) as (source, loaded):
            loaded.scenes = list(source.scenes)
        if len(loaded.scenes) != 1:
            for imported in loaded.scenes:
                bpy.data.scenes.remove(imported)
            raise ValueError("Expected one generated scene")
        imported = loaded.scenes[0]
        group = bpy.data.collections.new(payload["operation"])
        try:
            for obj in imported.collection.objects:
                group.objects.link(obj)
            for child in imported.collection.children:
                group.children.link(child)
            scene.collection.children.link(group)
            bpy.context.view_layer.update()
            after = capture()
            error = verify_append(before, after, expected, payload["precision"])
            return {"scene": after, "deviation": error}
        except Exception:
            bpy.data.collections.remove(group)
            raise
        finally:
            bpy.data.scenes.remove(imported)
    if payload["kind"] == "shot":
        if capture()["digest"] != payload["expected"]:
            return {"stale": True}
        return render_shot(payload)
    state = capture()
    if payload["kind"] == "build":
        return build(payload, state)
    if payload["kind"] == "restyle":
        return restyle(payload, state)
    if payload.get("known") == state["digest"]:
        return {"unchanged": True}
    return {"scene": state}
