"""Prepare CUE4Parse's glTF geometry and Rebirth material maps for a portrait."""

import argparse
import csv
import json
import math
from pathlib import Path
import re
import struct
import sys

import bpy
from mathutils import Matrix, Quaternion, Vector

sys.path.insert(0, str(Path(__file__).resolve().parent))
from portrait_uuu import local_matrix


def bind_matrices(path):
    with path.open('rb') as stream:
        magic, version, _ = struct.unpack('<4sII', stream.read(12))
        length, kind = struct.unpack('<I4s', stream.read(8))
        if magic != b'glTF' or version != 2 or kind != b'JSON':
            raise ValueError(f'Expected a glTF 2.0 binary from CUE4Parse: {path}')
        graph = json.loads(stream.read(length))

    nodes = graph['nodes']
    parents = {child: index for index, node in enumerate(nodes)
               for child in node.get('children', [])}
    joints = {index for skin in graph['skins'] for index in skin['joints']}
    gltf_to_blender = Matrix.Rotation(math.pi / 2, 4, 'X')
    blender_to_gltf = gltf_to_blender.transposed()
    global_matrices = {}

    def global_matrix(index):
        if index not in global_matrices:
            node = nodes[index]
            if 'matrix' in node:
                values = node['matrix']
                local = Matrix([values[i:i + 4] for i in range(0, 16, 4)]).transposed()
            else:
                x, y, z, w = node.get('rotation', (0, 0, 0, 1))
                local = Matrix.LocRotScale(Vector(node.get('translation', (0, 0, 0))),
                                           Quaternion((w, x, y, z)),
                                           Vector(node.get('scale', (1, 1, 1))))
            global_matrices[index] = (global_matrix(parents[index]) @ local
                                      if index in parents else local)
        return global_matrices[index]

    binds = {}
    for index in joints:
        matrix = gltf_to_blender @ global_matrix(index) @ blender_to_gltf
        matrix.translation *= 100  # glTF metres to Rebirth centimetres
        name = nodes[index]['name'].casefold()
        if name in binds:
            raise ValueError(f'Duplicate glTF joint name: {name}')
        binds[name] = matrix
    return binds


def read_snapshot(path):
    with path.open(encoding='utf-8-sig', newline='') as stream:
        rows = csv.reader(stream, delimiter='\t')
        header = next(rows, [])
        if header[:11] != ['bone', 'x', 'y', 'z', 'qx', 'qy', 'qz', 'qw', 'sx', 'sy', 'sz']:
            raise ValueError('Unsupported rePoser bone snapshot')
        return {row[0].casefold(): local_matrix(tuple(map(float, row[1:11])))
                for row in rows if row}


def apply_pose(rig, bind, snapshot, attachment):
    posed = {}
    matched = 0
    # Blender's bones use display-oriented axes. The raw joint matrices in
    # glTF preserve the original axes used by the game snapshot.
    for data_bone in rig.data.bones:
        bone = rig.pose.bones[data_bone.name]
        name = bone.name.casefold()
        rest = data_bone.matrix_local
        parent = bone.parent
        if name in snapshot and name in bind:
            target = snapshot[name] @ bind[name].inverted() @ rest
            matched += 1
        elif parent:
            target = posed[parent.name] @ parent.bone.matrix_local.inverted() @ rest
        else:
            target = rest
        posed[bone.name] = target
        if parent:
            bone.matrix_basis = data_bone.convert_local_to_pose(
                target, rest, parent_matrix=posed[parent.name],
                parent_matrix_local=parent.bone.matrix_local, invert=True)
        else:
            bone.matrix_basis = rest.inverted() @ target
    required = 1 if attachment else max(1, min(len(snapshot), len(bind)) * .55)
    if matched < required:
        raise ValueError(f'Only {matched} preview bones matched {rig.name}')
    return matched


def configure_material(material, params, files):
    tree = material.node_tree
    tree.nodes.clear()
    shader = tree.nodes.new('ShaderNodeBsdfPrincipled')
    output = tree.nodes.new('ShaderNodeOutputMaterial')
    tree.links.new(shader.outputs['BSDF'], output.inputs['Surface'])
    definitions = params.get('Textures') or {}
    roles = {}
    for role, reference in definitions.items():
        if reference and (path := reference.get('ObjectPath')):
            roles[role] = files.get(Path(path.rsplit('.', 1)[0]).name.casefold())

    def image_node(choices, non_color=False):
        path = next((roles[role] for role in choices if roles.get(role)), None)
        if not path:
            return None
        node = tree.nodes.new('ShaderNodeTexImage')
        node.image = bpy.data.images.load(str(path), check_existing=True)
        if non_color:
            node.image.colorspace_settings.name = 'Non-Color'
        return node

    color = image_node(('Color', 'BaseColor', 'PM_Diffuse', 'Diffuse'))
    if color:
        tree.links.new(color.outputs['Color'], shader.inputs['Base Color'])
    elif roles.get('MateriaContext'):
        # The palette atlas is indexed by the game shader. Without those
        # slot parameters the portrait reference uses an unlit socket color.
        shader.inputs['Base Color'].default_value = (0, 0, 0, 1)
    if normal := image_node(('Normal', 'PM_Normals'), True):
        transform = tree.nodes.new('ShaderNodeNormalMap')
        tree.links.new(normal.outputs['Color'], transform.inputs['Color'])
        tree.links.new(transform.outputs['Normal'], shader.inputs['Normal'])
    for socket in ('Roughness', 'Metallic'):
        if tex := image_node((socket,), True):
            tree.links.new(tex.outputs['Color'], shader.inputs[socket])

    # Keep hair cards and masked equipment on the exported coverage map.
    hair = any(word in material.name.casefold() for word in ('hair', 'brow', 'lash', 'sideburn'))
    if hair or params.get('BlendMode', 0) in (1, 2):
        if coverage := image_node(('Coverage', 'Opacity'), True):
            coverage['retrofitsCoverage'] = True
            tree.links.new(coverage.outputs['Color'], shader.inputs['Alpha'])
        elif hair and (occlusion := image_node(('WideOcclusion',), True)):
            tree.links.new(occlusion.outputs['Color'], shader.inputs['Alpha'])
        elif color:
            tree.links.new(color.outputs['Alpha'], shader.inputs['Alpha'])


def import_model(directory, snapshot, attachment):
    model, = directory.rglob('*.glb')
    before = set(bpy.context.scene.objects)
    bpy.ops.import_scene.gltf(filepath=str(model), bone_heuristic='TEMPERANCE')
    added = set(bpy.context.scene.objects) - before
    rig, = [obj for obj in added if obj.type == 'ARMATURE']
    mesh, = [obj for obj in added if obj.type == 'MESH' and
             any(mod.type == 'ARMATURE' and mod.object == rig for mod in obj.modifiers)]
    mesh['reposer_attachment'] = attachment
    for obj in (rig, mesh):
        obj.data.transform(Matrix.Scale(100, 4))

    files = {path.stem.casefold(): path for path in sorted(directory.rglob('*.png'))}
    metadata = {path.stem.casefold(): path for path in sorted(directory.rglob('*.json'))}
    for material in set(mesh.data.materials):
        if not material:
            continue
        name = re.sub(r'\.\d{3}$', '', material.name).casefold()
        if path := metadata.get(name):
            configure_material(material, json.loads(path.read_text(encoding='utf-8-sig')), files)

    matched = apply_pose(rig, bind_matrices(model), snapshot, attachment)
    print(f'Posed {model.stem} using {matched} sampled bones and glTF bind matrices.', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--mesh', type=Path, required=True, help='CUE4Parse export directory')
    parser.add_argument('--attachment', type=Path, action='append', default=[])
    parser.add_argument('--pose', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:])
    snapshot = read_snapshot(args.pose)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    import_model(args.mesh, snapshot, attachment=False)
    for directory in args.attachment:
        import_model(directory, snapshot, attachment=True)
    bpy.context.view_layer.update()
    bpy.ops.file.pack_all()
    bpy.ops.wm.save_as_mainfile(filepath=str(args.output))


if __name__ == '__main__':
    main()
