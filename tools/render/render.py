"""Renders the headphone pictures the app shows, plus where its callouts point.

Models (neither is in the repo; download the GLB from Sketchfab):

- wh-1000xm5: "Sony wh 1000xm5" by Angelica_Andreasson, CC BY 4.0
  (https://sketchfab.com/3d-models/sony-wh-1000xm5-6012e71450874d7594968a607d9fffce),
  the 2k-texture GLB.
- wh-1000xm4: "SONY headphone WH-1000XM4" by Chizuko V, CC BY 4.0
  (https://sketchfab.com/3d-models/none-f90f76c75d8143eb97eb49844050aa26).

    blender -b --factory-startup --python tools/render/render.py -- MODEL MODEL.glb OUT_DIR [SAMPLES]

where MODEL is wh-1000xm5 or wh-1000xm4. Writes OUT_DIR/MODEL-black.png,
OUT_DIR/MODEL-white.png and OUT_DIR/MODEL.hotspots ("name x y", 0–1 from the
image's top left).

Changes from the original models: materials made matte, recoloured where the
model's own colour isn't black or white; the XM4 shaded smooth and the big
L and R inside its ear cups removed.
"""
import math
import os
import sys

import bpy
import mathutils
from bpy_extras.object_utils import world_to_camera_view

args = sys.argv[sys.argv.index("--") + 1:]
MODEL, GLB, OUT = args[0], args[1], args[2]
SAMPLES = int(args[3]) if len(args) > 3 else 128
SIZE = 1600          # square frame before cropping to the headphones
AZIMUTH, ELEVATION = -40.0, -4.0   # the right cup's touch panel faces the camera
MARGIN = 0.02        # of the frame, around the cropped headphones


def load():
    for obj in list(bpy.data.objects):
        bpy.data.objects.remove(obj, do_unlink=True)
    bpy.ops.import_scene.gltf(filepath=GLB)
    return [obj for obj in bpy.data.objects if obj.type == 'MESH']


def world_vertices(obj):
    return [obj.matrix_world @ vertex.co for vertex in obj.data.vertices]


def part(meshes, parent):
    return [v for obj in meshes if obj.parent and obj.parent.name.startswith(parent) for v in world_vertices(obj)]


def centroid(points):
    return sum(points, mathutils.Vector()) / len(points)


def floor_roughness(tree, node, floor_value):
    rough = node.inputs["Roughness"]
    floor = tree.nodes.new("ShaderNodeMath")
    floor.operation = 'MAXIMUM'
    floor.inputs[1].default_value = floor_value
    if rough.is_linked:
        tree.links.new(rough.links[0].from_socket, floor.inputs[0])
    else:
        floor.inputs[0].default_value = rough.default_value
    tree.links.new(floor.outputs[0], rough)


class Xm5:
    """Separate parts with their own materials; white plastic and leather."""

    name = "wh-1000xm5"
    light_scale = 1.0

    @staticmethod
    def prepare(meshes, finish):
        """Soft-touch plastic, not glossy; black recolours the white and leather parts."""
        for material in bpy.data.materials:
            name = material.name.lower()
            if not material.use_nodes or "metal" in name or "lamp" in name:
                continue
            tree = material.node_tree
            for node in tree.nodes:
                if node.type != 'BSDF_PRINCIPLED':
                    continue
                floor_roughness(tree, node, 0.72)
                node.inputs["Specular IOR Level"].default_value = 0.22
                if "Coat Weight" in node.inputs:
                    node.inputs["Coat Weight"].default_value = 0.0
                if finish == "black" and any(key in name for key in ("white", "leather", "material.001")):
                    base = node.inputs["Base Color"]
                    mix = tree.nodes.new("ShaderNodeMix")
                    mix.data_type = 'RGBA'
                    mix.blend_type = 'MULTIPLY'
                    mix.inputs["Factor"].default_value = 1.0
                    mix.inputs["B"].default_value = (0.07, 0.07, 0.075, 1)
                    if base.is_linked:
                        tree.links.new(base.links[0].from_socket, mix.inputs["A"])
                    else:
                        mix.inputs["A"].default_value = base.default_value
                    tree.links.new(mix.outputs["Result"], base)

    @staticmethod
    def targets(meshes):
        """Callout targets in world space. y < 0 is the right cup."""
        outer = part(meshes, "outer cup 1")
        face = min(p.y for p in outer)
        return {
            # The middle of the right cup's flat outer face.
            "touch_panel": mathutils.Vector((centroid(outer).x, face, centroid(outer).z)),
            # The front microphone slit on the right cup.
            "microphone": centroid(part(meshes, "Hole 1.3")),
            # The left ear pad faces the camera; the wear sensor sits behind it.
            "wear_sensor": centroid(part(meshes, "ear puff.001")),
            # The right cup's USB-C port, for the battery.
            "battery": centroid(part(meshes, "Cube.003")),
        }


class Xm4:
    """One mesh with a baked texture atlas, in the model's blue."""

    name = "wh-1000xm4"
    light_scale = 1.09

    @staticmethod
    def prepare(meshes, finish):
        for obj in meshes:
            for polygon in obj.data.polygons:
                polygon.use_smooth = True
        tree = meshes[0].active_material.node_tree
        nodes, links = tree.nodes, tree.links
        bsdf = nodes["Principled BSDF"]
        texture = nodes["Image Texture"]

        def new(kind, **settings):
            node = nodes.new(kind)
            for key, value in settings.items():
                setattr(node, key, value)
            return node

        def remap(socket, from_min, from_max, to_min, to_max):
            node = new("ShaderNodeMapRange", clamp=True)
            links.new(socket, node.inputs["Value"])
            node.inputs["From Min"].default_value = from_min
            node.inputs["From Max"].default_value = from_max
            node.inputs["To Min"].default_value = to_min
            node.inputs["To Max"].default_value = to_max
            return node.outputs["Result"]

        def maths(operation, a, b):
            node = new("ShaderNodeMath", operation=operation)
            for index, value in enumerate((a, b)):
                if isinstance(value, float):
                    node.inputs[index].default_value = value
                else:
                    links.new(value, node.inputs[index])
            return node.outputs[0]

        def tint(colour, shade):
            """colour times a grey of the given shade."""
            rgb = new("ShaderNodeRGB")
            rgb.outputs[0].default_value = colour
            grey = new("ShaderNodeCombineColor")
            for index in range(3):
                links.new(shade, grey.inputs[index])
            mix = new("ShaderNodeMix", data_type='RGBA', blend_type='MULTIPLY')
            mix.inputs["Factor"].default_value = 1.0
            links.new(rgb.outputs[0], mix.inputs["A"])
            links.new(grey.outputs[0], mix.inputs["B"])
            return mix.outputs["Result"]

        def blend(factor, a, b):
            mix = new("ShaderNodeMix", data_type='RGBA')
            links.new(factor, mix.inputs["Factor"])
            links.new(a, mix.inputs["A"])
            links.new(b, mix.inputs["B"])
            return mix.outputs["Result"]

        # The big L and R printed on the inner cloth: darken both discs in the
        # atlas to the cloth's grey so only the cloth is left.
        uv = new("ShaderNodeUVMap")
        inside = None
        for centre in ((0.950, 0.946), (0.695, 0.158)):
            distance = new("ShaderNodeVectorMath", operation='DISTANCE')
            links.new(uv.outputs["UV"], distance.inputs[0])
            distance.inputs[1].default_value = (*centre, 0.0)
            disc = maths('LESS_THAN', distance.outputs["Value"], 0.05)
            inside = disc if inside is None else maths('MAXIMUM', inside, disc)
        cloth = new("ShaderNodeMix", data_type='RGBA', blend_type='DARKEN')
        links.new(inside, cloth.inputs["Factor"])
        links.new(texture.outputs["Color"], cloth.inputs["A"])
        cloth.inputs["B"].default_value = (0.0062, 0.0062, 0.0062, 1)
        colour = cloth.outputs["Result"]

        hsv = new("ShaderNodeSeparateColor", mode='HSV')
        links.new(colour, hsv.inputs["Color"])
        hue, saturation, value = hsv.outputs[0], hsv.outputs[1], hsv.outputs[2]
        # The blue body, keeping its shading; the silver bands, red L/R dots and
        # copper microphone rings keep their colour.
        blue = maths('MULTIPLY',
                     remap(maths('ABSOLUTE', maths('SUBTRACT', hue, 0.64), 0.0), 0.06, 0.12, 1.0, 0.0),
                     remap(saturation, 0.35, 0.55, 0.0, 1.0))
        body = {"black": (0.045, 0.045, 0.048, 1), "white": (0.55, 0.53, 0.50, 1)}[finish]
        base = blend(blue, colour, tint(body, remap(value, 0.0, 0.13, 0.0, 1.0)))
        if finish == "white":
            # The dark grey pads and cushions turn light grey.
            grey = maths('MULTIPLY',
                         remap(saturation, 0.12, 0.2, 1.0, 0.0),
                         remap(value, 0.002, 0.006, 0.0, 1.0))
            grey = maths('MULTIPLY', grey, remap(value, 0.05, 0.1, 1.0, 0.0))
            base = blend(grey, base, tint((0.42, 0.40, 0.37, 1), remap(value, 0.0, 0.012, 0.0, 1.0)))
        links.new(base, bsdf.inputs["Base Color"])
        floor_roughness(tree, bsdf, 0.7)
        specular = bsdf.inputs["Specular IOR Level"]
        if specular.is_linked:
            links.remove(specular.links[0])
        specular.default_value = 0.25

    @staticmethod
    def targets(meshes):
        """Callout targets in world space. y < 0 is the right cup, x > 0 faces the camera."""
        points = [v for obj in meshes for v in world_vertices(obj)]
        cups = [p for p in points if p.z < 0.8]
        normals = [(obj.matrix_world @ v.co, (obj.matrix_world.to_3x3() @ v.normal).normalized())
                   for obj in meshes for v in obj.data.vertices]
        # The copper-ringed microphone on the right cup, found from the texture.
        microphone = copper(meshes, lambda p: p.y < 0)
        # The right cup's outer face below the microphone's band: its middle, on the surface.
        face = [p for p, n in normals if p.y < -1.0 and p.z < microphone.z and n.y < -0.6]
        middle_x = (min(p.x for p in face) + max(p.x for p in face)) / 2
        middle_z = (min(p.z for p in face) + max(p.z for p in face)) / 2
        near = [p for p in cups if p.y < 0 and abs(p.x - middle_x) < 0.06 and abs(p.z - middle_z) < 0.06]
        touch = min(near, key=lambda p: p.y)
        # The left cup's inner cloth, where the proximity sensor sits.
        inner = [p for p, n in normals if 0.4 < p.y < 1.0 and p.z < 0.6 and n.y < -0.9]
        # The bottom of the left cup; the model has no ports to aim at.
        left = [p for p in cups if p.y > 0.7]
        low = min(p.z for p in left)
        return {
            "touch_panel": touch,
            "microphone": microphone,
            "wear_sensor": centroid(inner),
            "battery": centroid([p for p in left if p.z < low + 0.08]),
        }


def copper(meshes, keep):
    """The centre of the copper-coloured texels on the kept side of the mesh."""
    import colorsys
    import numpy

    image = meshes[0].active_material.node_tree.nodes["Image Texture"].image
    width, height = image.size
    pixels = numpy.empty(width * height * 4, dtype=numpy.float32)
    image.pixels.foreach_get(pixels)
    pixels = pixels.reshape(height, width, 4)
    found = []
    for obj in meshes:
        mesh = obj.data
        uv = mesh.uv_layers.active.data
        for loop in mesh.loops:
            u, v = uv[loop.index].uv
            r, g, b, _ = pixels[min(int(v * height), height - 1) % height, min(int(u * width), width - 1) % width]
            hue, saturation, value = colorsys.rgb_to_hsv(r, g, b)
            point = obj.matrix_world @ mesh.vertices[loop.vertex_index].co
            if 0.02 < hue < 0.12 and saturation > 0.4 and value > 0.15 and keep(point):
                found.append(point)
    return centroid(found)


MODELS = {model.name: model for model in (Xm5, Xm4)}


def render(model, finish):
    meshes = load()
    model.prepare(meshes, finish)
    points = [v for obj in meshes for v in world_vertices(obj)]
    lo = mathutils.Vector((min(p.x for p in points), min(p.y for p in points), min(p.z for p in points)))
    hi = mathutils.Vector((max(p.x for p in points), max(p.y for p in points), max(p.z for p in points)))
    center, radius = (lo + hi) / 2, (hi - lo).length / 2

    scene = bpy.context.scene
    scene.render.engine = 'CYCLES'
    scene.cycles.samples = SAMPLES
    scene.cycles.use_denoising = True
    scene.render.film_transparent = True
    scene.render.resolution_x = scene.render.resolution_y = SIZE
    scene.render.image_settings.file_format = 'PNG'
    scene.render.image_settings.color_mode = 'RGBA'
    scene.render.image_settings.compression = 100
    scene.view_settings.view_transform = 'AgX'
    scene.view_settings.look = 'AgX - Medium High Contrast'

    world = bpy.data.worlds.new("studio")
    scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.05, 0.05, 0.05, 1)
    world.node_tree.nodes["Background"].inputs[1].default_value = 0.6

    def spherical(az, el, dist):
        az, el = math.radians(az), math.radians(el)
        return center + mathutils.Vector((math.cos(el) * math.cos(az), math.cos(el) * math.sin(az), math.sin(el))) * dist

    def look_at(obj):
        obj.rotation_euler = (center - obj.location).to_track_quat('-Z', 'Y').to_euler()

    camera_data = bpy.data.cameras.new("camera")
    camera_data.lens = 85
    camera = bpy.data.objects.new("camera", camera_data)
    scene.collection.objects.link(camera)
    scene.camera = camera
    fov = 2 * math.atan(camera_data.sensor_width / 2 / camera_data.lens)
    camera.location = spherical(AZIMUTH, ELEVATION, radius / math.sin(fov / 2) * 1.02)
    look_at(camera)

    # Black needs much stronger edge light to stand out on the app's dark background.
    boost = 2.2 if finish == "black" else 1.0
    for name, az, el, energy, size in [
        ("key", -40, 35, 900, 4), ("fill", 60, 10, 250, 5), ("rim", 170, 25, 980, 3),
        ("rim2", -150, 40, 500, 3), ("top", 0, 80, 300, 4),
    ]:
        light_data = bpy.data.lights.new(name, 'AREA')
        light_data.energy = energy * boost * model.light_scale ** 2
        light_data.size = size * model.light_scale
        light = bpy.data.objects.new(name, light_data)
        scene.collection.objects.link(light)
        light.location = spherical(AZIMUTH + az, el, radius * 4)
        look_at(light)
    bpy.context.view_layer.update()

    # Crop to the headphones.
    projected = [world_to_camera_view(scene, camera, p) for p in points]
    x0 = max(min(p.x for p in projected) - MARGIN, 0.0)
    x1 = min(max(p.x for p in projected) + MARGIN, 1.0)
    y0 = max(min(p.y for p in projected) - MARGIN, 0.0)
    y1 = min(max(p.y for p in projected) + MARGIN, 1.0)
    scene.render.use_border = True
    scene.render.use_crop_to_border = True
    scene.render.border_min_x, scene.render.border_max_x = x0, x1
    scene.render.border_min_y, scene.render.border_max_y = y0, y1

    scene.render.filepath = os.path.join(OUT, f"{model.name}-{finish}.png")
    bpy.ops.render.render(write_still=True)

    # Callout targets, as 0–1 positions in the cropped image.
    lines = []
    for name, target in model.targets(meshes).items():
        view = world_to_camera_view(scene, camera, target)
        x = (view.x - x0) / (x1 - x0)
        y = 1 - (view.y - y0) / (y1 - y0)
        lines.append(f"{name} {x:.4f} {y:.4f}")
    with open(os.path.join(OUT, f"{model.name}.hotspots"), "w") as out:
        out.write("# Written by tools/render/render.py; name x y from the top left, 0-1.\n")
        out.write("\n".join(lines) + "\n")


if MODEL not in MODELS:
    sys.exit(f"unknown model {MODEL!r}; expected one of {', '.join(MODELS)}")
for finish in ("black", "white"):
    render(MODELS[MODEL], finish)
