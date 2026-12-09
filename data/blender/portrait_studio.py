"""Reuse a character's calibrated Blender studio for compatible outfit meshes."""

from collections import Counter
from pathlib import Path


def uv_signature(mesh, slot, channel):
    uv = mesh.uv_layers[channel].data
    return Counter((round(uv[i].uv.x, 4), round(uv[i].uv.y, 4))
                   for face in mesh.polygons if face.material_index == slot
                   for i in face.loop_indices)


def compatible_uv(source, source_slot, target, target_slot):
    return (len(source.uv_layers) == len(target.uv_layers)
            and all(uv_signature(source, source_slot, i) ==
                    uv_signature(target, target_slot, i)
                    for i in range(len(source.uv_layers))))


def compatible_eye_uv(source, source_slot, target, target_slot):
    """Eye meshes may be retriangulated but keep the same UV-channel correspondence."""
    if len(source.uv_layers) != len(target.uv_layers):
        return False
    def signature(mesh, slot):
        layers = [uv.data for uv in mesh.uv_layers]
        return {tuple((round(layer[i].uv.x, 4), round(layer[i].uv.y, 4)) for layer in layers)
                for face in mesh.polygons if face.material_index == slot for i in face.loop_indices}
    a, b = signature(source, source_slot), signature(target, target_slot)
    return bool(a) and a == b


def transfer_pose(source, target):
    import math
    from mathutils import Matrix

    shared = set(source.pose.bones.keys()) & set(target.pose.bones.keys())
    if len(shared) < 0.9 * len(source.pose.bones):
        raise ValueError(f"Incompatible rig: {len(shared)} shared bones")
    for name in shared:
        a, b = source.data.bones[name], target.data.bones[name]
        parent = lambda bone: bone.parent.name if bone.parent else None
        error = a.matrix_local.to_quaternion().rotation_difference(
            b.matrix_local.to_quaternion()).angle
        if (parent(a) != parent(b) or min(error, abs(2 * math.pi - error)) > 0.01
                or (a.head_local - b.head_local).length > 0.1):
            raise ValueError(f"Incompatible rest transform: {name}")
    target.animation_data_clear()
    target.data.pose_position = 'POSE'
    for bone in target.pose.bones:
        bone.matrix_basis = (source.pose.bones[bone.name].matrix_basis.copy()
                             if bone.name in shared else Matrix.Identity(4))
    return len(shared)


def material_images(material):
    return [n.image for n in material.node_tree.nodes
            if n.type == 'TEX_IMAGE' and n.image] if material.use_nodes else []


def repair_skin_weights(source, target, rig, spec):
    """Copy weights only for verified corresponding skin vertices near named joints."""
    from mathutils.kdtree import KDTree

    def skin_vertices(obj):
        return sorted({v for f in obj.data.polygons
                       if 'skin' in obj.data.materials[f.material_index].name.lower()
                       for v in f.vertices})

    src, dst = skin_vertices(source), skin_vertices(target)
    if not src or not dst:
        raise ValueError('Skin-weight repair requires skin material slots on both meshes')
    kd = KDTree(len(src))
    for i in src:
        kd.insert(source.data.vertices[i].co, i)
    kd.balance()
    centers = [rig.data.bones[n].head_local for n in spec['joints']]
    radius = float(spec.get('radius', 8.0))
    tolerance = float(spec.get('tolerance', .02))
    copied = skipped = 0
    for i in dst:
        vertex = target.data.vertices[i]
        if not any((vertex.co - center).length <= radius for center in centers):
            continue
        _, j, distance = kd.find(vertex.co)
        if distance > tolerance:
            skipped += 1
            continue
        weights = {source.vertex_groups[g.group].name: g.weight
                   for g in source.data.vertices[j].groups if g.weight > 1e-6}
        if not weights or not all(n in rig.data.bones for n in weights):
            skipped += 1
            continue
        for group in list(vertex.groups):
            target.vertex_groups[group.group].remove([i])
        for name, weight in weights.items():
            group = target.vertex_groups.get(name) or target.vertex_groups.new(name=name)
            group.add([i], weight, 'REPLACE')
        copied += 1
    return {'copied': copied, 'skipped': skipped, 'joints': spec['joints']}


def map_image(images, suffix):
    import re
    return next((im for im in images if re.search(
        rf'_{suffix}\.[^.]+(?:\.\d+)?$', im.name, re.I)), None)


def repair_imported_normals(obj):
    """Clear degenerate imported normals, preserving valid custom normals."""
    import bpy
    from mathutils import Vector
    mesh = obj.data
    if not mesh.has_custom_normals or not mesh.loops:
        return {'status': 'no custom normals'}
    stride = max(1, len(mesh.loops) // 10000)
    normals = mesh.corner_normals
    sample = [normals[i].vector.copy() for i in range(0, len(mesh.loops), stride)]
    concentration = (sum(sample, Vector((0, 0, 0))) / len(sample)).length
    face_stride = max(1, len(mesh.polygons) // 10000)
    faces = [mesh.polygons[i].normal.copy() for i in range(0, len(mesh.polygons), face_stride)]
    face_concentration = (sum(faces, Vector((0, 0, 0))) / len(faces)).length
    report = {'normalConcentration': concentration, 'faceConcentration': face_concentration}
    if concentration > .98 and face_concentration < .9:
        view = bpy.context.view_layer
        previous = view.objects.active
        selected = list(bpy.context.selected_objects)
        try:
            for item in selected: item.select_set(False)
            obj.select_set(True)
            view.objects.active = obj
            status = bpy.ops.mesh.customdata_custom_splitnormals_clear()
            if 'FINISHED' not in status or mesh.has_custom_normals:
                raise ValueError('Could not clear corrupt custom split normals')
            mesh.update()
        finally:
            obj.select_set(False)
            for item in selected: item.select_set(True)
            view.objects.active = previous
        report['status'] = 'cleared degenerate custom normals'
    else:
        report['status'] = 'retained custom normals'
    return report


def apply_texture_driven_hair(material, albedo, coverage, normal_map=None, *,
                              roughness=.59, specular=.29, anisotropy=.25, coat=0.0,
                              shadow_fill=.09):
    """Render hair cards with the outfit's RGB, opacity, and strand normals."""
    tree = material.node_tree
    nodes, links = tree.nodes, tree.links
    shader = next(node for node in nodes if node.type == 'BSDF_PRINCIPLED')
    output = next(node for node in nodes if node.type == 'OUTPUT_MATERIAL' and node.is_active_output)
    diffuse = nodes.new('ShaderNodeTexImage')
    diffuse.image = albedo
    links.new(diffuse.outputs['Color'], shader.inputs['Base Color'])
    links.new(diffuse.outputs['Color'], shader.inputs['Emission Color'])
    shader.inputs['Emission Strength'].default_value = shadow_fill
    for name, value in [('Metallic', 0), ('Roughness', roughness), ('Specular IOR Level', specular),
                        ('Anisotropic', anisotropy), ('Coat Weight', coat), ('Coat Roughness', .18)]:
        socket = shader.inputs.get(name)
        if socket:
            for link in list(socket.links):
                links.remove(link)
            socket.default_value = value
    mask = nodes.new('ShaderNodeTexImage')
    mask.image = coverage
    links.new(mask.outputs['Color'], shader.inputs['Alpha'])
    if normal_map:
        strands = nodes.new('ShaderNodeTexImage')
        strands.image = normal_map
        normal = nodes.new('ShaderNodeNormalMap')
        normal.inputs['Strength'].default_value = .48
        links.new(strands.outputs['Color'], normal.inputs['Color'])
        links.new(normal.outputs['Normal'], shader.inputs['Normal'])
    links.new(shader.outputs['BSDF'], output.inputs['Surface'])


def apply_satin_hair(group):
    """Soften the Rebirth Hair shader's directional reflections."""
    tree = group.node_tree
    hair = tree.nodes.get('HairShaderMain')
    if hair is None:
        return False
    for name, strength in [('SpecColor', .46), ('MetalicColor', .37)]:
        socket = hair.inputs[name]
        color = socket.default_value
        socket.default_value = tuple(channel * strength for channel in color[:3]) + (color[3],)
    roughness = hair.inputs['Roughness']
    if roughness.is_linked:
        source = roughness.links[0].from_socket
        soften = tree.nodes.new('ShaderNodeMath')
        soften.operation = 'MULTIPLY_ADD'
        soften.inputs[1].default_value = .38
        soften.inputs[2].default_value = .45
        soften.use_clamp = True
        tree.links.new(source, soften.inputs[0])
        tree.links.new(soften.outputs[0], roughness)
    return True


def apply_portrait_hair_palette(group, shadow, highlight, fill):
    """Keep strand detail within a character's portrait palette."""
    tree = group.node_tree
    hair = tree.nodes['HairShaderMain']
    color = hair.inputs['Base Color']
    source = color.links[0].from_socket
    ramp = tree.nodes.new('ShaderNodeValToRGB')
    ramp.color_ramp.elements[0].color = (*shadow, 1)
    ramp.color_ramp.elements[1].position = .45
    ramp.color_ramp.elements[1].color = (*highlight, 1)
    tree.links.new(source, ramp.inputs[0])
    tree.links.new(ramp.outputs['Color'], color)

    # Place the color fill inside the coverage blend so gaps in hair cards
    # stay transparent.
    hair.node_tree = hair.node_tree.copy()
    nodes, links = hair.node_tree.nodes, hair.node_tree.links
    coverage = nodes['Mix Shader']
    lit = coverage.inputs[2].links[0].from_socket
    emission = nodes.new('ShaderNodeEmission')
    links.new(nodes['Group Input'].outputs['Base Color'], emission.inputs['Color'])
    emission.inputs['Strength'].default_value = fill
    combined = nodes.new('ShaderNodeAddShader')
    links.new(lit, combined.inputs[0])
    links.new(emission.outputs[0], combined.inputs[1])
    links.new(combined.outputs[0], coverage.inputs[2])


def apply_tifa_portrait_hair_palette(group):
    apply_portrait_hair_palette(group, (.038, .024, .017), (.078, .049, .034), .24)
    hair = group.node_tree.nodes['HairShaderMain']
    for name in ('SpecColor', 'MetalicColor'):
        socket = hair.inputs[name]
        color = socket.default_value
        socket.default_value = (*(channel * .63 for channel in color[:3]), color[3])


def rebuild_materials(source, target, rules):
    import bpy
    report = []
    for i, uv in enumerate(target.uv_layers):
        uv.name = f'UV{i}'
    target.uv_layers[0].active_render = True
    for i, original in enumerate(list(target.materials)):
        if not original:
            raise ValueError(f'Empty material slot {i}')
        rule = rules.get(original.name)
        if rule is None:
            report.append(f'{original.name}: unconfigured; retained')
            continue
        kind = rule['kind']
        template = bpy.data.materials[rule['template']] if 'template' in rule else original
        if kind == 'reuse':
            slot = source.materials.find(template.name)
            compatible = slot >= 0 and compatible_uv(source, slot, target, i)
            if not compatible and slot >= 0 and template.name == 'PC0002_00_Eye':
                compatible = compatible_eye_uv(source, slot, target, i)
                if compatible:
                    report.append(f'{original.name}: identical eye UV coordinates; triangulation differs')
            if not compatible:
                if rule.get('allowUvFallback'):
                    report.append(f'{original.name}: UV mismatch; retained imported shader for review')
                    continue
                raise ValueError(f'UV layout differs: {original.name}; use texture-preserving reconstruction')
        mat = template.copy()
        mat.name = f'Portrait - {original.name}'
        tree = mat.node_tree
        images = material_images(original)
        for node in tree.nodes:
            if node.type == 'UVMAP' and node.uv_map in {'LightmapUV', 'EXTRAUVS0'}:
                node.uv_map = 'UV1'
        if kind == 'standard':
            group = next(n for n in tree.nodes if n.type == 'GROUP')
            for socket, suffix in {'Base Color':'C','UE Normal':'N','Roughness':'Mg',
                                   'Occlusion':'O','Metallic':'Mr'}.items():
                inp = group.inputs[socket]
                img = map_image(images, suffix)
                if img is None:
                    if socket in {'Base Color', 'UE Normal'}:
                        raise ValueError(f'{original.name}: missing {suffix} map')
                    if inp.is_linked:
                        node = inp.links[0].from_node
                        tree.links.remove(inp.links[0])
                        if node.type == 'TEX_IMAGE': tree.nodes.remove(node)
                    report.append(f'{original.name}: missing {suffix}; template default used')
                elif inp.is_linked and inp.links[0].from_node.type == 'TEX_IMAGE':
                    inp.links[0].from_node.image = img
                else:
                    node = tree.nodes.new('ShaderNodeTexImage'); node.image = img
                    tree.links.new(node.outputs['Color'], inp)
        elif kind == 'skin':
            normal = next(n for n in tree.nodes if n.type == 'NORMAL_MAP')
            shader = next(n for n in tree.nodes if n.type == 'BSDF_PRINCIPLED')
            tex = normal.inputs['Color'].links[0].from_socket
            tree.nodes.remove(normal)
            group = tree.nodes.new('ShaderNodeGroup')
            group.node_tree = bpy.data.node_groups[rule['normalGroup']]
            group.inputs['Normal Strength'].default_value = float(rule.get('normalStrength', 1))
            tree.links.new(tex, group.inputs['UE Normal'])
            tree.links.new(group.outputs['Normal'], shader.inputs['Normal'])
            shader.inputs['Specular IOR Level'].default_value = .5
        elif kind == 'hair':
            group = next(n for n in tree.nodes if n.type == 'GROUP')
            group.node_tree = group.node_tree.copy()
            for node in group.node_tree.nodes:
                if node.type == 'UVMAP': node.uv_map = 'UV1'
                if node.type == 'TEX_IMAGE':
                    suffix = {'PreviewUVImage.001':'C', 'PreviewUVImage.002':'Mg',
                              'PreviewUVImage.003':'O'}.get(node.name)
                    if suffix and (img := map_image(images, suffix)):
                        node.image = img
            if apply_satin_hair(group) and template.name.startswith('PC0002_'):
                apply_tifa_portrait_hair_palette(group)
        elif kind != 'reuse':
            raise ValueError(f'Unknown material rule: {kind}')
        target.materials[i] = mat
        report.append(f'{original.name}: {kind}')
    return report


def orient_face_toward_camera(scene, mesh, rig, spec):
    """Correct excessive face yaw by rotating the entire posed outfit, not its bones."""
    import bpy
    import math
    from mathutils import Matrix, Vector

    bpy.context.view_layer.update()
    bones = {b.name.casefold(): b for b in rig.pose.bones}
    landmarks = [bones.get(n) for n in ('l_eye', 'r_eye', 'c_nose_a')]
    if any(b is None for b in landmarks):
        return {'status': 'skipped: missing face landmarks'}
    left, right, nose = [rig.matrix_world @ b.head for b in landmarks]
    across = left - right
    across.z = 0
    if across.length < 1e-6:
        return {'status': 'skipped: degenerate eye axis'}
    forward = across.cross(Vector((0, 0, 1))).normalized()
    if forward.dot(nose - (left + right) / 2) < 0:
        forward.negate()
    evaluated = mesh.evaluated_get(bpy.context.evaluated_depsgraph_get())
    center = sum((evaluated.matrix_world @ Vector(c) for c in evaluated.bound_box), Vector()) / 8
    toward = scene.camera.matrix_world.translation - center
    toward.z = 0
    if toward.length < 1e-6:
        return {'status': 'skipped: degenerate camera direction'}
    toward.normalize()
    yaw = math.degrees(math.atan2(forward.cross(toward).z, forward.dot(toward)))
    limit = float(spec.get('faceYawLimit', 35))
    residual = float(spec.get('faceYawTarget', 15))
    if not 0 <= residual <= limit <= 90:
        raise ValueError('Require 0 <= faceYawTarget <= faceYawLimit <= 90')
    correction = yaw - math.copysign(residual, yaw) if abs(yaw) > limit else 0.0
    if correction:
        transform = Matrix.Translation(center) @ Matrix.Rotation(math.radians(correction), 4, 'Z') @ Matrix.Translation(-center)
        # A child mesh already follows its armature; unparented meshes must move too.
        parent = mesh.parent
        while parent and parent != rig:
            parent = parent.parent
        mesh_world = mesh.matrix_world.copy()
        rig.matrix_world = transform @ rig.matrix_world
        if parent != rig:
            mesh.matrix_world = transform @ mesh_world
        bpy.context.view_layer.update()
    return {'status': 'rotated' if correction else 'unchanged', 'initialYaw': yaw,
            'modelYawCorrection': correction, 'remainingYaw': yaw - correction}


def preview_camera_rotation(path):
    import math
    from mathutils import Matrix, Quaternion

    values = tuple(map(float, path.read_text().split()))
    if len(values) != 11 or not all(map(math.isfinite, values)):
        raise ValueError('Invalid rePoser camera snapshot')
    pitch, yaw, roll = map(math.radians, values[:3])
    lx, ly, lz, lw, wx, wy, wz, ww = values[3:]
    local = Quaternion((lw, -lx, ly, -lz)).normalized()
    world = Quaternion((ww, -wx, wy, -wz)).normalized()
    component_to_world = world @ local.inverted()
    # Reflect Unreal Y, then map Blender camera right, up and back to the
    # converted Unreal right (-Y), up (+Z) and back (-X).
    camera_axes = Matrix(((0, 0, -1), (-1, 0, 0), (0, 1, 0)))
    view = (Quaternion((0, 0, 1), -yaw)
            @ Quaternion((0, 1, 0), -pitch)
            @ Quaternion((1, 0, 0), roll))
    return component_to_world.inverted() @ view @ camera_axes.to_quaternion()


def apply_billboard_style(scene, mesh, rig, spec):
    """Frame a new outfit for a left-aligned, shin-cropped menu portrait."""
    import bpy
    from mathutils import Vector, Matrix
    import math

    view = bpy.context.view_layer
    view.update()
    evaluated = mesh.evaluated_get(bpy.context.evaluated_depsgraph_get())
    points = [evaluated.matrix_world @ v.co for v in evaluated.data.vertices]
    center = sum((evaluated.matrix_world @ Vector(c) for c in evaluated.bound_box), Vector()) / 8
    camera = scene.camera
    direction = camera.matrix_world.to_translation() - center
    direction.z = 0
    direction.normalize()
    direction = Matrix.Rotation(math.radians(float(spec.get('cameraYaw', 0))), 3, 'Z') @ direction
    direction.z = float(spec.get('cameraElevation', .045))
    direction.normalize()
    rotation = (-direction).to_track_quat('-Z', 'Y')
    if 'cameraRotation' in spec:
        rotation = spec['cameraRotation']
        direction = rotation @ Vector((0, 0, 1))
    right = rotation @ Vector((1, 0, 0))
    up = rotation @ Vector((0, 1, 0))
    top = max(p.dot(up) for p in points)
    bottom = min(p.dot(up) for p in points)
    height = top - bottom
    if height <= 0:
        raise ValueError('Portrait subject has no vertical extent')
    frame = float(spec.get('fixedFrame', height / float(spec.get('subjectHeight', 1.18))))
    head = rig.pose.bones.get(spec.get('headBone', 'C_Head_a'))
    anchor = (rig.matrix_world @ head.head).dot(right) if head else center.dot(right)
    anchor_x = float(spec.get('headX', .29))
    top_margin = float(spec.get('topMargin', .016))
    vertical = top - (.5 - top_margin) * frame
    if head and 'anchorHeight' in spec:
        vertical = (rig.matrix_world @ head.head).dot(up) - (.5 - float(spec['anchorHeight'])) * frame
    target = right * (anchor + (.5 - anchor_x) * frame) + up * vertical + direction * center.dot(direction)
    camera.location = target + direction * height * 2.5
    camera.rotation_euler = rotation.to_euler()
    camera.data.type = 'ORTHO'
    camera.data.ortho_scale = frame
    camera.data.clip_start = height * .01
    camera.data.clip_end = height * 10
    camera.data.shift_x = camera.data.shift_y = 0
    scene.render.resolution_x = scene.render.resolution_y = 1024

    # A directional studio lighting rig emphasizes face and material depth.
    for obj in scene.objects:
        if obj.type == 'LIGHT': obj.hide_render = True
    for name, offset, power, size, color in (
        ('Billboard Key', (-.85, .85, 1.05), 36, .55, (1., .94, .88)),
        ('Billboard Fill', (.75, .25, .85), 7, .9, (.89, .94, 1.)),
        ('Billboard Rim', (.5, .65, -.75), 5, .65, (1., .96, .91)),
    ):
        light = bpy.data.lights.new(name, 'AREA')
        light.energy = power * height ** 2
        light.size = size * height
        light.color = color
        obj = bpy.data.objects.new(name, light)
        scene.collection.objects.link(obj)
        x, y, z = offset
        focus = center + up * height * .2
        obj.location = focus + height * (right*x + up*y + direction*z)
        obj.rotation_euler = (focus - obj.location).to_track_quat('-Z', 'Y').to_euler()
    scene.view_settings.look = spec.get('look', 'AgX - Medium High Contrast')
    scene.view_settings.exposure += float(spec.get('exposure', -.2))
    scene.render.use_compositing = False
    scene.render.use_sequencer = False
    return {'headX': anchor_x, 'topMargin': top_margin, 'subjectHeight': height/frame}


def render_studio(model, job, destination, draft):
    import bpy
    studio = job['studio']
    bpy.ops.wm.open_mainfile(filepath=str(Path(studio['template']).resolve()),
                            load_ui=False, use_scripts=False)
    scene = bpy.context.scene
    source = bpy.data.objects[studio['sourceRig']]
    source_mesh = bpy.data.objects[studio['sourceMesh']]
    if model.suffix.lower() != '.blend':
        raise ValueError('Studio mode currently requires a prepared outfit .blend')
    with bpy.data.libraries.load(str(model), link=False) as (available, imported):
        imported.objects = [studio['targetRig'], studio['targetMesh']]
        if not all(n in available.objects for n in imported.objects):
            raise ValueError('Target rig or mesh not in outfit file')
    target, mesh = imported.objects
    if target.type != 'ARMATURE' or mesh.type != 'MESH' or not any(
            mod.type == 'ARMATURE' and mod.object == target for mod in mesh.modifiers):
        raise ValueError('Prepared outfit mesh must be bound to the specified target rig')
    collection = bpy.data.collections.new('Portrait outfit')
    scene.collection.children.link(collection)
    for obj in imported.objects: collection.objects.link(obj)
    pose_report = None
    if studio.get('uuuPose'):
        # Captures specify absolute parent-local transforms on the outfit rig.
        # Do not copy template pose offsets or require identical rest bones first.
        count = len(set(source.pose.bones.keys()) & set(target.pose.bones.keys()))
        target.animation_data_clear()
        from portrait_uuu import apply_uuu_pose
        pose_report = apply_uuu_pose(target, studio['uuuPose'],
                                     unit_scale=float(studio.get('uuuUnitScale', 1.0)),
                                     tree=int(studio.get('uuuTree', 0)))
        pose_report.pop('names')
        coverage = pose_report['matched'] / len(target.pose.bones)
        if coverage < float(studio.get('minimumPoseCoverage', 0)):
            raise ValueError(f'Captured pose only covers {coverage:.1%} of the target rig; verify the equipped outfit')
    else:
        count = transfer_pose(source, target)
    bpy.context.view_layer.update()
    normal_report = repair_imported_normals(mesh)
    weight_report = None
    if studio.get('skinWeightRepair'):
        weight_report = repair_skin_weights(source_mesh, mesh, target,
                                            studio['skinWeightRepair'])
    notes = rebuild_materials(source_mesh.data, mesh.data, studio['materials'])
    for obj in scene.objects:
        if obj.type == 'MESH' and obj != mesh:
            obj.hide_render = True
            obj.hide_set(True)
    # Keep the calibrated camera, lights, world and native framing.  A small
    # per-outfit exposure correction can compensate for different materials.
    scene.view_settings.exposure += float(studio.get('exposureOffset', 0))
    framing = None
    if studio.get('billboardStyle') is not None:
        spec = studio['billboardStyle']
        facing = None
        if spec.get('autoFaceCamera', bool(studio.get('uuuPose')) and 'cameraYaw' not in spec):
            facing = orient_face_toward_camera(scene, mesh, target, spec)
        framing = apply_billboard_style(scene, mesh, target, spec)
        if facing is not None:
            framing['faceOrientation'] = facing
    scene.render.film_transparent = True
    scene.render.resolution_percentage = 50 if draft else 100
    scene.render.image_settings.file_format = 'PNG'
    scene.render.image_settings.color_mode = 'RGBA'
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = destination.with_suffix('.tmp.png')
    scene.render.filepath = str(temporary)
    bpy.context.view_layer.update()
    bpy.ops.render.render(write_still=True)
    temporary.replace(destination)
    if studio.get('saveBlend'):
        scene.render.filepath = str(destination)
        bpy.ops.wm.save_as_mainfile(filepath=str(destination.with_suffix('.blend')), copy=True)
    print(f'{count} shared bones; ' + '; '.join(notes), flush=True)
    return {'sharedBones': count, 'outfitOnlyBones': len(target.pose.bones) - count,
            'materialReport': notes, 'exposure': scene.view_settings.exposure,
            'camera': scene.camera.name, 'normalReport': normal_report,
            'uuuPoseReport': pose_report, 'skinWeightReport': weight_report,
            'billboardStyle': framing}
