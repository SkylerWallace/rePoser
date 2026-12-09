"""Reuse the studio eyes, lashes, and lip shading on compatible Tifa outfits."""

from collections import Counter
import re

import bpy


STUDIO_MATERIALS = {
    'head': 'Tifa_Head_nude',
    'eye': 'PC0002_00_Eye',
    'eyelash': 'PC0002_09_Eyelash',
}


def material_name(material):
    return re.sub(r'\.\d{3,}$', '', material.name).casefold()


def uv_layout(mesh, slot, channel):
    coords = mesh.uv_layers[channel].data
    return Counter((round(coords[index].uv.x, 4), round(coords[index].uv.y, 4))
                   for polygon in mesh.polygons if polygon.material_index == slot
                   for index in polygon.loop_indices)


def remap_uv_nodes(tree, channels, visited):
    if tree in visited:
        return
    visited.add(tree)
    for node in tree.nodes:
        if node.type == 'GROUP' and node.node_tree:
            remap_uv_nodes(node.node_tree, channels, visited)
        elif node.type == 'UVMAP' and node.uv_map in channels:
            node.uv_map = channels[node.uv_map]


def apply_face_studio(target, path):
    template_mesh = 'PC0002_04_LOD0'
    with bpy.data.libraries.load(str(path.resolve(strict=True)), link=False) as (available, loaded):
        if template_mesh not in available.meshes:
            raise ValueError(f'{path} has no Tifa studio mesh {template_mesh}')
        loaded.meshes = [template_mesh]
    source, = loaded.meshes
    mesh = target.data
    report = []
    visited = set()
    source_slots = {material_name(material): index
                    for index, material in enumerate(source.materials) if material}
    try:
        for slot, current in enumerate(mesh.materials):
            if not current:
                continue
            name = material_name(current)
            match = re.fullmatch(r'pc0002_\d{2}_(head|eye|eyelash)', name)
            role = 'head' if name == 'tifahead' else match[1] if match else None
            if role is None:
                continue
            template_name = STUDIO_MATERIALS[role]
            # Blender suffixes appended names that already exist on the outfit.
            source_slot = source_slots.get(template_name.casefold())
            if source_slot is None:
                raise ValueError(f'Tifa studio is missing {template_name}')
            if len(mesh.uv_layers) < len(source.uv_layers) or any(
                    uv_layout(source, source_slot, index) != uv_layout(mesh, slot, index)
                    for index in range(len(source.uv_layers))):
                print(f'Kept {current.name}: UV layout differs from {template_name}.', flush=True)
                continue
            channels = {layer.name: mesh.uv_layers[index].name
                        for index, layer in enumerate(source.uv_layers)}
            if len(source.uv_layers) > 1:
                channels.update(LightmapUV=mesh.uv_layers[1].name,
                                EXTRAUVS0=mesh.uv_layers[1].name)
            material = source.materials[source_slot]
            remap_uv_nodes(material.node_tree, channels, visited)
            if role == 'head':
                mesh.materials[slot] = add_studio_lips(current, material, mesh.uv_layers[0].name)
                report.append(f'{current.name} → studio lip shading')
            else:
                mesh.materials[slot] = material
                report.append(f'{current.name} → {template_name}')
    finally:
        bpy.data.meshes.remove(source)
    return report


def add_studio_lips(current, studio_material, uv_map):
    studio = studio_material.node_tree
    material = current.copy()
    material.name = f'{current.name} with studio lips'
    nodes, links = material.node_tree.nodes, material.node_tree.links

    # Retain the studio shader's inputs and normals in the lip area.
    copies = {}
    for node in studio.nodes:
        if node.type == 'OUTPUT_MATERIAL':
            continue
        copy = nodes.new(node.bl_idname)
        copy.label = f'Studio lips · {node.name}'
        copy.location = (node.location.x, node.location.y - 700)
        if node.type == 'TEX_IMAGE':
            copy.image = node.image
            copy.interpolation = node.interpolation
            copy.extension = node.extension
            copy.projection = node.projection
        elif node.type == 'GROUP':
            copy.node_tree = node.node_tree
        elif node.type == 'BSDF_PRINCIPLED':
            copy.distribution = node.distribution
            copy.subsurface_method = node.subsurface_method
        for old_input, new_input in zip(node.inputs, copy.inputs):
            if hasattr(old_input, 'default_value'):
                new_input.default_value = old_input.default_value
        copies[node] = copy

    def matching_socket(sockets, source_socket):
        return next(socket for socket in sockets if socket.identifier == source_socket.identifier)

    studio_surface = None
    for link in studio.links:
        sender = matching_socket(copies[link.from_node].outputs, link.from_socket)
        if link.to_node.type == 'OUTPUT_MATERIAL':
            if link.to_socket.name == 'Surface':
                studio_surface = sender
        else:
            receiver = matching_socket(copies[link.to_node].inputs, link.to_socket)
            links.new(sender, receiver)
    assert studio_surface is not None

    # Place a feathered mask around the lips in the face color atlas.
    uv = nodes.new('ShaderNodeUVMap')
    uv.uv_map = uv_map
    offset = nodes.new('ShaderNodeVectorMath')
    offset.operation = 'SUBTRACT'
    offset.inputs[1].default_value = (.5, 1.0 - 303.0 / 512, 0.0)
    links.new(uv.outputs['UV'], offset.inputs[0])
    scale = nodes.new('ShaderNodeVectorMath')
    scale.operation = 'MULTIPLY'
    scale.inputs[1].default_value = (1.0 / .09, 1.0 / .049, 0.0)
    links.new(offset.outputs['Vector'], scale.inputs[0])
    distance = nodes.new('ShaderNodeVectorMath')
    distance.operation = 'LENGTH'
    links.new(scale.outputs['Vector'], distance.inputs[0])
    mask = nodes.new('ShaderNodeMapRange')
    mask.label = 'Feather around lips on the face UV atlas'
    mask.interpolation_type = 'SMOOTHERSTEP'
    mask.inputs['From Min'].default_value = .82
    mask.inputs['From Max'].default_value = 1.0
    mask.inputs['To Min'].default_value = 1.0
    mask.inputs['To Max'].default_value = 0.0
    links.new(distance.outputs['Value'], mask.inputs['Value'])
    output = next(node for node in nodes if node.type == 'OUTPUT_MATERIAL' and node.is_active_output)
    base_surface = output.inputs['Surface'].links[0].from_socket
    mix = nodes.new('ShaderNodeMixShader')
    mix.label = 'CUE4Parse face with studio lip shading'
    links.new(mask.outputs['Result'], mix.inputs[0])
    links.new(base_surface, mix.inputs[1])
    links.new(studio_surface, mix.inputs[2])
    links.new(mix.outputs[0], output.inputs['Surface'])
    for index, node in enumerate((uv, offset, scale, distance, mask, mix)):
        node.location = (-850 + 180 * index, 420)
    return material
