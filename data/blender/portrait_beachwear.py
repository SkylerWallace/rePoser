"""Render a clothing-only pass and add a translucent mannequin silhouette."""
import argparse
import json
from pathlib import Path
import re
import struct
import sys
import zlib

import bpy
import bmesh
import numpy as np


def read_rgba(path):
    image = bpy.data.images.load(str(path), check_existing=False)
    try:
        image.colorspace_settings.name = 'Non-Color'
        w, h = image.size
        pixels = np.empty(w * h * 4, dtype=np.float32)
        image.pixels.foreach_get(pixels)
        return pixels.reshape(h, w, 4)[::-1].copy()
    finally:
        bpy.data.images.remove(image)


def write_rgba(path, rgba):
    h, w, _ = rgba.shape
    data = np.rint(np.clip(rgba, 0, 1) * 255).astype(np.uint8)
    def chunk(kind, payload):
        return struct.pack('>I', len(payload)) + kind + payload + struct.pack('>I', zlib.crc32(kind + payload))
    rows = b''.join(b'\0' + row.tobytes() for row in data)
    path.write_bytes(b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 6, 0, 0, 0)) +
                     chunk(b'sRGB', b'\0') + chunk(b'IDAT', zlib.compress(rows, 6)) + chunk(b'IEND', b''))


def shop_photo(silhouette, clothing, opacity):
    """Composite a generated silhouette into a square shop texture."""
    size = 512
    x, y = np.meshgrid(np.arange(size) + .5 - size / 2, np.arange(size) + .5 - size / 2)
    angle = np.deg2rad(6)
    u = x * np.cos(angle) + y * np.sin(angle)
    v = y * np.cos(angle) - x * np.sin(angle)
    half_width, half_height = 176, 216
    edge = np.maximum(abs(u) - half_width, abs(v) - half_height)
    card_alpha = np.clip(.5 - edge, 0, 1)
    shadow = .19 * np.clip(1 - np.maximum(
        np.maximum(abs(u - 3) - half_width, abs(v - 5) - half_height), 0) / 10, 0, 1)
    photo_alpha = np.clip(.5 - np.maximum(abs(u) - 164, np.maximum(-204 - v, v - 150)), 0, 1)
    # Recover the body mask from the existing composite and its clothing pass.
    clothes_alpha = clothing[..., 3]
    denominator = opacity * (1 - clothes_alpha)
    body = np.divide(silhouette[..., 3] - clothes_alpha, denominator,
                     out=np.zeros_like(clothes_alpha), where=denominator > .01).clip(0, 1)
    occupied_y, occupied_x = np.nonzero((clothes_alpha > .08) | (silhouette[..., 3] > .08))
    if not occupied_x.size:
        raise ValueError('Shop portrait has no visible subject')
    left, right = occupied_x.min(), occupied_x.max()
    top, bottom = occupied_y.min(), occupied_y.max()
    scale = min(304 / (right - left + 1), 342 / (bottom - top + 1))
    source_x = u / scale + (left + right) / 2
    source_y = (v - 150) / scale + bottom
    valid = ((source_x >= 0) & (source_x < body.shape[1]) &
             (source_y >= 0) & (source_y < body.shape[0]))
    sx = np.rint(source_x).astype(int).clip(0, body.shape[1] - 1)
    sy = np.rint(source_y).astype(int).clip(0, body.shape[0] - 1)
    gray = (.89 - .23 * np.clip((v + 204) / 354, 0, 1))[..., None]
    mannequin = (body[sy, sx] * valid)[..., None]
    photo = gray * (1 - mannequin) + .44 * mannequin
    coverage = (clothes_alpha[sy, sx] * valid)[..., None]
    photo = photo * (1 - coverage) + clothing[sy, sx, :3] * coverage
    color = 1 - photo_alpha[..., None] * (1 - photo)
    alpha = card_alpha + shadow * (1 - card_alpha)
    rgb = np.divide(color * card_alpha[..., None], alpha[..., None],
                    out=np.zeros_like(color), where=alpha[..., None] > 0)
    return np.concatenate([rgb, alpha[..., None]], axis=-1)


def mask_material(name, shader_type):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    tree = material.node_tree
    tree.nodes.clear()
    shader = tree.nodes.new(shader_type)
    output = tree.nodes.new('ShaderNodeOutputMaterial')
    tree.links.new(shader.outputs[0], output.inputs['Surface'])
    return material


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--portrait', type=Path, required=True, help='Existing normal RGBA portrait matching the opened blend')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--mesh', action='append', help='Mesh object to mask. Repeat for multipart scenes.')
    parser.add_argument('--opacity', type=float, default=.38)
    parser.add_argument('--color', default='D9E4EB', help='Silhouette RGB hex color')
    parser.add_argument('--body-material', action='append', default=[], help='Additional exact material name to mask')
    parser.add_argument('--silhouette-material', action='append', default=[], help='Additional material to show only in the silhouette')
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:] if argv is None else argv)
    if not 0 <= args.opacity <= 1 or not re.fullmatch('[0-9A-Fa-f]{6}', args.color):
        parser.error('Expected opacity 0–1 and a six-digit RGB color')
    args.output = args.output.resolve()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    clothes = args.output.with_name(args.output.stem + '-clothing.png')
    if args.portrait.resolve() in (args.output, clothes):
        parser.error('Do not overwrite the original portrait')
    full = read_rgba(args.portrait.resolve())
    scene = bpy.context.scene
    holdout = mask_material('Beachwear Body Holdout', 'ShaderNodeHoldout')
    masked, retained = [], []
    for name in args.mesh or ['Portrait Mesh']:
        body, clothes_slots = mask_mesh(bpy.data.objects[name], holdout, args)
        masked.extend(body)
        retained.extend(clothes_slots)
    if not masked or not retained:
        raise ValueError('Need both body and clothing materials; inspect the material slots')
    scene.render.film_transparent = True
    scene.render.image_settings.file_format = 'PNG'
    scene.render.image_settings.color_mode = 'RGBA'
    scene.render.image_settings.color_depth = '8'
    scene.render.filepath = str(clothes)
    bpy.ops.render.render(write_still=True)
    foreground = read_rgba(clothes)
    if foreground.shape != full.shape:
        raise ValueError('Normal and clothing render dimensions differ')
    fg_a = foreground[..., 3:4]
    bg_a = full[..., 3:4] * args.opacity
    bg_rgb = np.array([int(args.color[i:i+2], 16) / 255 for i in (0, 2, 4)])
    alpha = fg_a + bg_a * (1 - fg_a)
    rgb = np.divide(foreground[..., :3] * fg_a + bg_rgb * bg_a * (1 - fg_a), alpha,
                    out=np.zeros_like(foreground[..., :3]), where=alpha > 0)
    silhouette = np.concatenate([rgb, alpha], axis=-1)
    write_rgba(args.output, shop_photo(silhouette, foreground, args.opacity))
    args.output.with_suffix('.json').write_text(json.dumps({'bodyMaterials': masked, 'clothingMaterials': retained,
        'silhouetteOpacity': args.opacity, 'silhouetteColor': args.color, 'source': str(args.portrait.resolve())}, indent=2))
    print(f'Beachwear portrait: {args.output}', flush=True)


def mask_mesh(mesh, holdout, args):
    masked, retained = [], []
    hidden_slots = set()
    if mesh.data.users > 1:
        mesh.data = mesh.data.copy()
    for i, slot in enumerate(mesh.material_slots):
        name = slot.material.name if slot.material else ''
        simplified = name.casefold()
        # Keep wearable accessories, shoes, and clothing as-is. Hair is invisible
        # in the clothes pass; its real alpha silhouette comes from the normal PNG.
        if name in args.silhouette_material:
            hidden_slots.add(i)
            masked.append(name)
        elif name in args.body_material:
            mesh.material_slots[i].material = holdout
            masked.append(name)
        elif any(x in simplified for x in ('hairclip', 'hairband', 'hairpin', 'headphone', 'headset')):
            retained.append(name)
        elif any(x in simplified for x in ('hair', 'eyebrow', 'eyelash', 'beard', 'sideburn')):
            hidden_slots.add(i)
            masked.append(name)
        elif any(x in simplified for x in ('skin', 'head', 'mouth', 'eye', 'teeth', 'tongue')):
            mesh.material_slots[i].material = holdout
            masked.append(name)
        else:
            retained.append(name)
    if hidden_slots:
        geometry = bmesh.new()
        try:
            geometry.from_mesh(mesh.data)
            hidden_faces = [face for face in geometry.faces if face.material_index in hidden_slots]
            bmesh.ops.delete(geometry, geom=hidden_faces, context='FACES')
            geometry.to_mesh(mesh.data)
        finally:
            geometry.free()
    return masked, retained


if __name__ == '__main__':
    main()
