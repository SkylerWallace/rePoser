"""Render a retroFITS portrait from a textured, rigged Blender model."""
import argparse
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
CHARACTERS = dict(zip(
    ('cloud', 'barret', 'tifa', 'aerith', 'red', 'yuffie', 'cait-sith',
     'zack', 'sephiroth', 'vincent', 'cid'),
    ('0000', '0001', '0002', '0003', '0004', '0005', '0007', '0009',
     '0010', '0011', '0012'),
))


def infer_character(mesh, rig):
    codes = {code for name in [mesh.name, mesh.data.name, rig.name,
                                *(m.name for m in mesh.data.materials if m)]
             for code in re.findall(r'pc(000[0-57])(?=[_. -]|$)', name.casefold())}
    if len(codes) == 1:
        return next(key for key, value in CHARACTERS.items() if value in codes)
    return None


def texture_lookup(folders):
    paths = {}
    for root in folders:
        for path in sorted(root.resolve().rglob('*.png')):
            paths.setdefault(path.stem.casefold(), path)
    images = {Path(img.filepath).stem.casefold(): img for img in bpy.data.images if img.filepath}

    def load(key, non_color=False):
        if key in images:
            image = images[key]
        elif key in paths:
            image = bpy.data.images.load(str(paths[key]), check_existing=True)
        else:
            return None
        image.colorspace_settings.name = 'Non-Color' if non_color else 'sRGB'
        return image
    return load


def coverage_uv(mesh, material, image, pixels):
    """Find a populated mask UV layer when the active layer misses the atlas."""
    import numpy as np

    width, height = image.size
    mask = pixels.reshape(height, width, 4)[:, :, 0]
    slots = {index for index, entry in enumerate(mesh.data.materials) if entry == material}
    indices = [index for face in mesh.data.polygons if face.material_index in slots
               for index in face.loop_indices]
    if not indices:
        return None
    active = next((layer for layer in mesh.data.uv_layers if layer.active_render), None)
    strengths = {}
    for layer in mesh.data.uv_layers:
        coords = np.array([layer.data[index].uv[:] for index in indices]) % 1
        strengths[layer.name] = float(mask[(coords[:, 1] * height).astype(int),
                                           (coords[:, 0] * width).astype(int)].mean())
    if not active or strengths[active.name] > .02:
        return None
    best = max(strengths, key=strengths.get)
    return best if strengths[best] > .1 else None


def hair_maps(mesh, load_texture, character, studio):
    code = CHARACTERS[character]
    for material in {material for material in mesh.data.materials if material and material.node_tree}:
        name = material.name.casefold()
        if not any(word in name for word in ('hair', 'bangs', 'ponytail', 'sideburn', 'beard')):
            continue
        if any(word in name for word in ('hairacc', 'clip', 'band', 'lash', 'brow')):
            continue
        shader = next((n for n in material.node_tree.nodes if n.type == 'BSDF_PRINCIPLED'), None)
        if shader is None:
            print(f'Keeping authored hair material: {material.name}')
            continue
        linked = shader.inputs['Base Color'].links
        node = linked[0].from_node if linked else None
        asset = re.search(r'(?:pc|np)\d{4}_\d{2}_hair', name)
        albedo = node.image if node and node.type == 'TEX_IMAGE' else None
        if 'sideburn' in name and not linked and shader.inputs['Alpha'].is_linked:
            reference = load_texture(f'pc{code}_00_hair_c')
            if reference:
                import numpy as np
                pixels = np.empty(len(reference.pixels), dtype=np.float32)
                reference.pixels.foreach_get(pixels)
                rgb = pixels.reshape(-1, 4)[::16, :3]
                visible_mask = np.max(rgb, axis=1) > .015
                stock_coverage = load_texture(f'pc{code}_00_hair_a', non_color=True)
                if stock_coverage and tuple(stock_coverage.size) == tuple(reference.size):
                    stock_mask = np.empty(len(stock_coverage.pixels), dtype=np.float32)
                    stock_coverage.pixels.foreach_get(stock_mask)
                    visible_mask &= stock_mask[::64] > .5
                visible = rgb[visible_mask]
                if len(visible):
                    # The diffuse approximation for a coverage-only card
                    # needs the stock hair's strand-shadow range.
                    tint = np.quantile(visible, .20, axis=0)
                    if not reference.is_float:
                        # Image nodes decode byte sRGB images automatically.
                        # Here we sampled their raw pixels for a shader input.
                        tint = np.where(tint <= .04045, tint / 12.92, ((tint + .055) / 1.055) ** 2.4)
                    shader.inputs['Base Color'].default_value = (*tint, 1)
                    shader.inputs['Roughness'].default_value = .55
                    shader.inputs['Specular IOR Level'].default_value = .22
                    print(f'Using the character hair color for coverage-only material: {material.name}')
            mask_node = shader.inputs['Alpha'].links[0].from_node
            if mask_node.type == 'TEX_IMAGE' and mask_node.image and not mask_node.inputs['Vector'].is_linked:
                import numpy as np
                pixels = np.empty(len(mask_node.image.pixels), dtype=np.float32)
                mask_node.image.pixels.foreach_get(pixels)
                if uv_name := coverage_uv(mesh, material, mask_node.image, pixels):
                    uv = material.node_tree.nodes.new('ShaderNodeUVMap')
                    uv.uv_map = uv_name
                    material.node_tree.links.new(uv.outputs['UV'], mask_node.inputs['Vector'])
                    print(f'Using coverage UV layer {uv_name} for {material.name}')
            continue
        if not albedo or re.search(r'_o(?:_|$)', Path(albedo.filepath).stem.casefold()):
            material_key = asset.group() if asset else re.sub(r'\.\d+$', '', name)
            albedo = load_texture(material_key + '_c') or load_texture(f'pc{code}_00_hair_c')
        if not albedo:
            print(f'Keeping authored hair material: {material.name}')
            continue
        stem = Path(albedo.filepath).stem.casefold().removesuffix('_c')

        def find_map(suffix):
            for key in (f'{stem}_{suffix}', f'pc{code}_00_hair_{suffix}'):
                if texture := load_texture(key, non_color=True):
                    return texture
            return None

        alpha_links = shader.inputs['Alpha'].links
        alpha_node = alpha_links[0].from_node if alpha_links else None
        authored_coverage = (alpha_node if alpha_node and alpha_node.type == 'TEX_IMAGE'
                             and alpha_node.get('retrofitsCoverage') and alpha_node.image else None)
        coverage = authored_coverage.image if authored_coverage else find_map('a')
        if coverage is None:
            print(f'Keeping existing hair coverage: {material.name} (no opacity map found)')
            continue
        finish = dict(roughness=.69, specular=.24, anisotropy=.34, coat=.02) if character == 'barret' else {
            'roughness': .29, 'specular': .72, 'anisotropy': .49, 'coat': .42}
        # Keep a prepared variant's own normal and UV mapping if available.
        normal = None if shader.inputs['Normal'].is_linked else find_map('n')
        studio.apply_texture_driven_hair(material, albedo, coverage, normal,
                                         shadow_fill=.19 if character != 'red' else .09, **finish)
        if authored_coverage and authored_coverage.inputs['Vector'].is_linked:
            mapped = authored_coverage.inputs['Vector'].links[0].from_socket
            mask = shader.inputs['Alpha'].links[0].from_node
            material.node_tree.links.new(mapped, mask.inputs['Vector'])
        if character == 'barret':
            add_short_hair_detail(material.node_tree, shader)


def add_short_hair_detail(tree, shader, strength=None):
    nodes, links = tree.nodes, tree.links
    coords = nodes.new('ShaderNodeTexCoord')
    grain = nodes.new('ShaderNodeTexNoise')
    grain.inputs['Scale'].default_value = 18
    grain.inputs['Detail'].default_value = 1
    links.new(coords.outputs['Object'], grain.inputs['Vector'])
    bump = nodes.new('ShaderNodeBump')
    bump.inputs['Strength'].default_value = .25
    bump.inputs['Distance'].default_value = .035
    if strength:
        links.new(strength, bump.inputs['Strength'])
    normal = shader.inputs['Normal']
    if normal.is_linked:
        links.new(normal.links[0].from_socket, bump.inputs['Normal'])
    links.new(grain.outputs['Fac'], bump.inputs['Height'])
    links.new(bump.outputs['Normal'], normal)


def add_barret_beard_detail(mesh, load_texture):
    for material in {m for m in mesh.data.materials if m and m.node_tree}:
        tree = material.node_tree
        shader = next((node for node in tree.nodes if node.type == 'BSDF_PRINCIPLED'), None)
        if not shader or not shader.inputs['Base Color'].is_linked:
            continue
        color = shader.inputs['Base Color'].links[0].from_node
        if color.type != 'TEX_IMAGE' or not color.image:
            continue
        source = Path(color.image.filepath).stem.casefold()
        if source not in ('pc0001_00_head_c', 'newface_c'):
            continue
        # Stock Barret's detail map marks the beard. ElectroArmor has its
        # own face atlas, so use the dark regions of that atlas for the grain.
        mask = tree.nodes.new('ShaderNodeMapRange')
        mask.inputs['To Min'].default_value = .27
        mask.inputs['To Max'].default_value = 0
        if source == 'pc0001_00_head_c' and (detail := load_texture('pc0001_00_head_br', non_color=True)):
            image = tree.nodes.new('ShaderNodeTexImage')
            image.image = detail
            tree.links.new(image.outputs['Color'], mask.inputs['Value'])
            mask.inputs['From Max'].default_value = .5
        else:
            tree.links.new(color.outputs['Color'], mask.inputs['Value'])
            mask.inputs['From Min'].default_value = .025
            mask.inputs['From Max'].default_value = .12
        add_short_hair_detail(tree, shader, mask.outputs['Result'])


def restore_skin_albedo(mesh, load_texture, character):
    for material in {m for m in mesh.data.materials if m and m.node_tree and 'skin' in m.name.casefold()}:
        tree = material.node_tree
        shader = next((node for node in tree.nodes if node.type == 'BSDF_PRINCIPLED'), None)
        if not shader:
            continue
        color = shader.inputs['Base Color']
        if color.is_linked:
            source = color.links[0].from_node
            if source.type != 'TEX_IMAGE' or not source.image:
                continue
            name = Path(source.image.filepath).stem.casefold()
            if not re.search(r'_o(?:_|$)', name):
                continue
        reference = load_texture(f'pc{CHARACTERS[character]}_00_skin_c')
        if reference:
            albedo = tree.nodes.new('ShaderNodeTexImage')
            albedo.image = reference
            tree.links.new(albedo.outputs['Color'], color)
            print(f'Using the character skin color for material without albedo: {material.name}')


def repair_face_materials(mesh, load_texture, character):
    code = CHARACTERS[character]
    for material in {m for m in mesh.data.materials if m and m.node_tree}:
        name = material.name.casefold()
        tree = material.node_tree
        nodes, links = tree.nodes, tree.links
        shader = next((n for n in nodes if n.type == 'BSDF_PRINCIPLED'), None)
        if shader is None:
            continue
        if character == 'red' and name.startswith(f'pc{code}_00_') and ('alpha' in name or 'fur' in name):
            layer = 'hair' if 'alpha' in name or 'hair' in name else 'fur'
            coverage = load_texture(f'pc{code}_00_{layer}_a', non_color=True)
            if coverage:
                mask = nodes.new('ShaderNodeTexImage')
                mask.image = coverage
                links.new(mask.outputs['Color'], shader.inputs['Alpha'])
            continue
        if character == 'red' or 'eye' not in name or any(word in name for word in ('brow', 'lash')):
            continue
        color = shader.inputs['Base Color']
        current = color.links[0].from_socket if color.is_linked else None
        if current and current.node.type == 'TEX_IMAGE' and current.node.image:
            source = Path(current.node.image.filepath).stem.casefold()
            if source.startswith(f'pc{code}_') and '_eye' in source and source.endswith('_c'):
                continue
        iris = next((image for key in (
            f'pc{code}_00_eye_large_c' if 'large' in name else f'pc{code}_00_eye_c',
            f'pc{code}_00_eyeball_c', f'pc{code}_00_eye_c',
        ) if (image := load_texture(key))), None)
        if not iris:
            continue
        uv = nodes.new('ShaderNodeTexCoord')
        center = nodes.new('ShaderNodeVectorMath')
        center.operation = 'SUBTRACT'
        center.inputs[1].default_value = (.5, .5, 0)
        links.new(uv.outputs['UV'], center.inputs[0])
        zoom = nodes.new('ShaderNodeVectorMath')
        zoom.operation = 'SCALE'
        zoom.inputs['Scale'].default_value = 2.2
        links.new(center.outputs[0], zoom.inputs[0])
        recenter = nodes.new('ShaderNodeVectorMath')
        recenter.operation = 'ADD'
        recenter.inputs[1].default_value = (.5, .5, 0)
        links.new(zoom.outputs[0], recenter.inputs[0])
        texture = nodes.new('ShaderNodeTexImage')
        texture.image = iris
        links.new(recenter.outputs[0], texture.inputs['Vector'])
        distance = nodes.new('ShaderNodeVectorMath')
        distance.operation = 'LENGTH'
        links.new(zoom.outputs[0], distance.inputs[0])
        edge = nodes.new('ShaderNodeMapRange')
        edge.inputs['From Min'].default_value = .43
        edge.inputs['From Max'].default_value = .49
        links.new(distance.outputs['Value'], edge.inputs['Value'])
        mix = nodes.new('ShaderNodeMixRGB')
        links.new(edge.outputs[0], mix.inputs[0])
        links.new(texture.outputs['Color'], mix.inputs[1])
        if current:
            links.new(current, mix.inputs[2])
        else:
            mix.inputs[2].default_value = (.72, .65, .59, 1)
        links.new(mix.outputs[0], color)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', required=True, type=Path, help='Textured .blend with an armature modifier')
    parser.add_argument('--mesh', help='Mesh object name when the scene has multiple rigged meshes')
    parser.add_argument('--character', choices=CHARACTERS, help='Required when character tags are missing or mixed')
    poses = parser.add_mutually_exclusive_group()
    poses.add_argument('--pose', type=Path, help='Apply a character UUU pose file')
    poses.add_argument('--preview-pose', type=Path, help='Apply a rePoser bone snapshot')
    parser.add_argument('--preview-view', type=Path, help='Match the preview camera angle')
    parser.add_argument('--tifa-face-studio', type=Path, help='Apply compatible face materials from the original Tifa studio')
    parser.add_argument('--output', type=Path, default=Path.cwd()/'portraits', help='Output directory')
    parser.add_argument('--name', help='Output filename stem')
    parser.add_argument('--silhouette', action='store_true', help='Also render a shop silhouette')
    parser.add_argument('--silhouette-opacity', type=float, default=.38, help='Mannequin opacity from 0 to 1')
    parser.add_argument('--silhouette-color', default='D9E4EB', help='Mannequin color as six RGB hex digits')
    parser.add_argument('--body-material', action='append', default=[], help='Additional skin material to mask')
    parser.add_argument('--silhouette-material', action='append', default=[], help='Additional hair material to exclude from the clothing pass')
    parser.add_argument('--face-camera', action=argparse.BooleanOptionalAction, default=None)
    parser.add_argument('--normalize-height', action=argparse.BooleanOptionalAction, default=True)
    parser.add_argument('--vertical-offset', type=float, default=0, help='Move the subject up by this fraction of the frame')
    parser.add_argument('--yaw', type=float, help='Explicit camera yaw in degrees')
    parser.add_argument('--scale', type=float, default=1, help='Subject magnification')
    parser.add_argument('--exposure', type=float, help='Override studio exposure in stops')
    parser.add_argument('--reset-bones', action='append', default=[], help='Reset bones whose names match this regex after applying the pose')
    parser.add_argument('--texture-dir', action='append', type=Path, default=[], help='Extra folder of exported texture maps')
    parser.add_argument('--keep-hair-materials', action='store_true', help='Use the model hair shaders as supplied')
    parser.add_argument('--resolution', type=int, default=1024)
    parser.add_argument('--samples', type=int, default=24)
    parser.add_argument('--save-blend', action='store_true', help='Save the posed scene before the silhouette pass')
    parser.add_argument('--blend-only', action='store_true', help='Save the posed scene without rendering')
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:])
    if args.blend_only and args.silhouette:
        parser.error('--silhouette requires a rendered portrait')
    if not args.model.is_file() or args.model.suffix.lower() != '.blend':
        parser.error('--model must point to an existing .blend')
    if args.scale <= 0 or args.resolution <= 0 or args.samples <= 0:
        parser.error('--scale, --resolution, and --samples must be positive')
    if args.name and not re.fullmatch(r'[A-Za-z0-9_-]+', args.name):
        parser.error('--name may contain letters, digits, underscores, and hyphens')
    if not 0 <= args.silhouette_opacity <= 1 or not re.fullmatch(r'[0-9A-Fa-f]{6}', args.silhouette_color):
        parser.error('Silhouette opacity must be 0–1 and its color must be six RGB hex digits')
    try:
        patterns = [re.compile(pattern, re.I) for pattern in args.reset_bones]
    except re.error as error:
        parser.error(f'Invalid --reset-bones pattern: {error}')

    import portrait_beachwear
    import portrait_studio as studio
    from portrait_uuu import apply_reposer_pose, apply_uuu_pose

    bpy.ops.wm.open_mainfile(filepath=str(args.model.resolve()), load_ui=False, use_scripts=False)
    scene = bpy.context.scene
    candidates = [(obj, modifier.object) for obj in scene.objects if obj.type == 'MESH'
                  and not obj.hide_render and not obj.get('reposer_attachment')
                  for modifier in obj.modifiers if modifier.type == 'ARMATURE' and modifier.object
                  and (not args.mesh or obj.name == args.mesh)]
    if len(candidates) != 1:
        parser.error('Select one visible armature-bound mesh with --mesh')
    mesh, rig = candidates[0]
    character = args.character or infer_character(mesh, rig)
    if not character:
        parser.error('Could not identify one character from the model. Specify --character.')
    pose = args.pose
    if pose and not pose.is_file():
        parser.error(f'Pose file does not exist: {pose}')
    if args.preview_pose:
        rig.animation_data_clear()
        print(f'Applied {apply_reposer_pose(rig, args.preview_pose)} preview bones.', flush=True)
        for attachment in scene.objects:
            if attachment.get('reposer_attachment'):
                armature = next(modifier.object for modifier in attachment.modifiers
                                if modifier.type == 'ARMATURE')
                count = apply_reposer_pose(armature, args.preview_pose, attachment=True)
                print(f'Posed attachment {attachment.name} using {count} preview bones.', flush=True)
    elif pose:
        rig.animation_data_clear()
        report = apply_uuu_pose(rig, pose)
        # Outfit-specific chains can add hundreds of target bones.
        comparable = min(len(rig.pose.bones), report['matched'] + report['unmapped'])
        if report['matched'] < .55 * comparable or (
                rig.pose.bones.get('C_Head_a') and 'C_Head_a' not in report['names']):
            parser.error(f'Pose matched only {report["matched"]}/{comparable} comparable bones or missed the head. '
                         'Specify a compatible --pose.')
    for bone in rig.pose.bones:
        if any(pattern.search(bone.name) for pattern in patterns):
            bone.matrix_basis.identity()
    if pose:
        print(f'Character: {character}. Pose: {pose.name}. Matched bones: {report["matched"]}.', flush=True)
    elif not args.preview_pose:
        print(f'Character: {character}. Using the pose saved in the Blender scene.', flush=True)
    for obj in scene.objects:
        if obj.type == 'MESH' and obj != mesh and not obj.get('reposer_attachment'):
            obj.hide_render = True
    load_texture = texture_lookup(args.texture_dir)
    restore_skin_albedo(mesh, load_texture, character)
    repair_face_materials(mesh, load_texture, character)
    if args.tifa_face_studio:
        if character != 'tifa':
            parser.error('--tifa-face-studio is only available for Tifa')
        from tifa_face_studio import apply_face_studio
        for change in apply_face_studio(mesh, args.tifa_face_studio):
            print(f'Tifa studio face: {change}', flush=True)
    if not args.keep_hair_materials:
        hair_maps(mesh, load_texture, character, studio)
        if character == 'barret':
            add_barret_beard_detail(mesh, load_texture)
    studio.repair_imported_normals(mesh)
    camera = bpy.data.objects.new('FITS Portrait Camera', bpy.data.cameras.new('FITS Portrait Camera'))
    scene.collection.objects.link(camera)
    scene.camera = camera
    camera.location = (450, 0, 90)
    scene.world = bpy.data.worlds.new('FITS Portrait World')
    scene.world.color = (.13, .13, .13)
    bpy.context.view_layer.update()

    red = character == 'red'
    style = dict(headX=.40 if red else .485, topMargin=.028, subjectHeight=1.81538 * args.scale,
                 cameraYaw=args.yaw if args.yaw is not None else (22 if red else 0),
                 cameraElevation=.18 if red else .045,
                 exposure=args.exposure if args.exposure is not None else (.85 if red else -.20))
    if args.normalize_height and rig.pose.bones.get('C_Head_a'):
        frame = {'red': 103, 'aerith': 94, 'yuffie': 94, 'cait-sith': 78}.get(character, 104)
        style.update(fixedFrame=frame / args.scale, anchorHeight=.59 if red else .19)
    face_camera = args.face_camera if args.face_camera is not None else not red and args.yaw is None
    if face_camera:
        print(studio.orient_face_toward_camera(scene, mesh, rig, dict(faceYawLimit=8, faceYawTarget=5)), flush=True)
    if args.preview_view:
        style['cameraRotation'] = studio.preview_camera_rotation(args.preview_view)
    studio.apply_billboard_style(scene, mesh, rig, style)
    from mathutils import Vector
    camera.location -= camera.rotation_euler.to_quaternion() @ Vector(
        (0, args.vertical_offset * camera.data.ortho_scale, 0))
    scene.render.engine = 'CYCLES'
    scene.cycles.device = 'CPU'
    scene.cycles.samples = args.samples
    scene.cycles.use_denoising = True
    scene.cycles.transparent_max_bounces = 64
    scene.render.film_transparent = True
    scene.render.resolution_x = scene.render.resolution_y = args.resolution
    scene.render.resolution_percentage = 100
    scene.render.image_settings.file_format = 'PNG'
    scene.render.image_settings.color_mode = 'RGBA'
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    stem = args.name or 'T_FITS_' + re.sub(r'[^A-Za-z0-9_-]+', '_', args.model.stem)
    portrait = output / (stem + '.png')
    if not args.blend_only:
        bpy.ops.render.render()
        bpy.data.images['Render Result'].save_render(filepath=str(portrait), scene=scene)
    if args.save_blend or args.blend_only:
        destination = portrait.with_suffix('.blend')
        if destination == args.model.resolve():
            parser.error('Choose a different output directory or --name to preserve the input .blend')
        bpy.ops.file.pack_all()
        bpy.ops.wm.save_as_mainfile(filepath=str(destination), copy=True)
    if args.silhouette:
        silhouette = ['--mesh', mesh.name, '--portrait', str(portrait),
                      '--output', str(output / (stem + '_shop.png')), '--opacity',
                      str(args.silhouette_opacity), '--color', args.silhouette_color]
        for flag, materials in [('--body-material', args.body_material),
                                ('--silhouette-material', args.silhouette_material)]:
            for material in materials:
                silhouette.extend([flag, material])
        portrait_beachwear.main(silhouette)
    print(f'Portrait output: {output}', flush=True)


if __name__ == '__main__':
    import bpy
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(HERE))
    main()
