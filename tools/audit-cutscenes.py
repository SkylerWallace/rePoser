"""Check installed Rebirth packages against rePoser's staging manifest without starting the game."""
import csv
import math
import argparse
from collections import Counter
import re
import struct
from pathlib import Path

def package_names(p):
    """Read the name batch from an uncompressed Rebirth IoStore export."""
    d = p.read_bytes()

    def u(i, b=d):
        return struct.unpack_from('<I', b, i)[0]
    i = 64
    names = []
    for _ in range(u(36) // 8 - 1):
        n = int.from_bytes(d[i:i + 2], 'big')
        i += 2
        if n & 32768:
            n = (n & 32767) * 2
            names.append(d[i:i + n].decode('utf-16le'))
        else:
            names.append(d[i:i + n].decode())
        i += n
    return names

def read_cast(p):
    """Decode the unversioned CutCharaID rows, including fields omitted by the zero mask."""
    a = package_names(p)
    d = p.read_bytes()
    i = sum(struct.unpack_from('<II', d, 52)) + 10

    def take(n):
        nonlocal i
        i += n
        return d[i - n:i]

    def u(n=4):
        return int.from_bytes(take(n), 'little')

    def name():
        b = a[u()]
        n = u()
        return b + ('_' + str(n - 1) if n else '')
    for _ in range(u()):
        key = name()
        if u(2) != 7552:
            raise ValueError(f'Unexpected cast format in {p}')
        mask = u(2)
        vals = []
        for j, w in enumerate([8] * 6 + [1, 4, 4, 0, 1, 12, 12, 4]):
            if mask & 1 << j:
                v = None
            elif w == 8:
                v = name()
            elif w == 0:
                v = [name() for _ in range(u())]
            elif w == 12:
                v = struct.unpack('<fff', take(12))
            else:
                v = u(w)
            vals.append(v)
        yield (key, vals)
    if i != len(d):
        raise ValueError(f'Unexpected cast size in {p}')

def table(path):
    """Resolve the frozen FName fixups and relative pointers in regional data objects."""
    d = path.read_bytes()

    def u(i, b=d):
        return struct.unpack_from('<I', b, i)[0]
    names = package_names(path)
    start = u(52) + u(56)
    l = u(start + (6 if u(16) & 8192 else 12))
    m = d[start + 32:start + 32 + l]
    f = d[start + 32 + l:]
    fix = {}
    i = 12
    for _ in range(u(8, f)):
        idx, num, c = struct.unpack_from('<III', f, i)
        i += 12
        name = names[idx] + ('_' + str(num - 1) if num else '')
        for off in struct.unpack_from('<%dI' % c, f, i):
            fix[off] = name
        i += 4 * c

    def ptr(i):
        return i + (struct.unpack_from('<q', m, i)[0] >> 1)

    def count(i):
        return u(i + 8, m)
    spec = ptr(56)
    base = ptr(72)
    stride = 0
    cols = []
    for i in range(spec, spec + count(56) * 12, 12):
        key = fix[i]
        t = u(i + 8, m)
        w = {2: 1, 7: 4, 9: 4, 10: 16, 11: 8}[t]
        arr = key.endswith('_Array')
        cols.append((key, stride, arr, w, t))
        stride += 16 if arr else w
    # Arrays and strings hold pointers, which align the row to eight bytes.
    align = 7 if any(arr or t == 10 for _, _, arr, _, t in cols) else 3
    stride = stride + align & ~align

    def value(i, t):
        if t == 11:
            return fix.get(i, '')
        if t == 10:
            return m[ptr(i):ptr(i) + 2 * count(i)].decode('utf-16le').rstrip('\x00')
        return struct.unpack_from({2: 'B', 7: 'i', 9: 'f'}[t], m, i)[0]
    for i in range(88, 88 + count(0) * 20, 20):
        row = base + stride * u(i + 8, m)
        r = {}
        for k, o, arr, w, t in cols:
            p = row + o
            v = [value(j, t) for j in range(ptr(p), ptr(p) + w * count(p), w)] if arr else value(p, t)
            if v:
                r[k] = v
        yield (fix[i], r)

def live_results(root):
    """Merge saved runtime logs. A start without a result is an interrupted test."""
    latest = {}
    for path in root.glob("live-*.tsv"):
        for line in path.read_text(encoding="utf8").splitlines():
            fields = line.split("\t", 4)
            if len(fields) != 5:
                continue
            timestamp, mode, key, result, detail = fields
            if result == "finished":
                continue
            if result == "start":
                result = "incomplete"
            if result == "ready" and detail.partition("absent=")[2]:
                result = "review"
            if int(timestamp) >= latest.get((key, mode), (0,))[0]:
                latest[key, mode] = (int(timestamp), result, detail)
    return latest


def sky_layer(label, skies):
    # Some banks store the full layer name. Older labels omit the separator
    # between Before and Mount. Only accept a unique installed package.
    if not label:
        return ""
    key = label.lower().removeprefix("0001-world_")
    candidates = [s for s in skies if s.removeprefix("0001-world_").replace("_", "") == key.replace("_", "")]
    return skies[candidates[0]] if len(candidates) == 1 else ""


def stock_lighting(root, scenes, skies):
    """Check the main sequence's light reference and index its authored controls."""
    rows, banks = [], {}
    for key, (bank, location, _, _) in scenes.items():
        if bank not in banks:
            banks[bank] = dict(table(root / f"{bank}-CutSceneList.uasset"))
        row = banks[bank].get(key, {})
        label = row.get("DebugSkySwitchLabel", "")
        light = key + "_Light"
        references = [n for n in package_names(root / f"{key}.uasset") if n.endswith("/" + light)]
        tracks = set(package_names(root / f"{light}.uasset"))
        if len(references) != 1 or "EndCinemaSequence" not in tracks:
            raise ValueError(f"Missing or ambiguous lighting sequence for {key}")
        controls = sorted(n.removeprefix("EndCinemaPostProcess") for n in tracks
                          if n.startswith("EndCinemaPostProcess"))
        rows.append([key, location, references[0], ",".join(controls), row.get("DebugSkyVolumeLabel", ""),
                     label, sky_layer(label, skies), row.get("DebugTimeSetDefaultSuffix", "")])
    with (root / "stock-lighting.tsv").open("w", encoding="utf8", newline="") as output:
        writer = csv.writer(output, delimiter="\t", lineterminator="\n")
        writer.writerow(["Scene", "Location", "Sequence", "Controls", "SkyVolume", "SkySwitch", "SkyLayer", "TimeSet"])
        writer.writerows(rows)
    print(len(rows), "stock lighting references verified")


def layout_packages(group, maps):
    """Load named subareas with both terrain and lights as complete, visible sets."""
    layers = group.split(",")
    leaves = {path.rsplit("/", 1)[-1] for path in layers}
    explicit = {}
    for leaf in leaves:
        if not leaf.endswith("_Terrain_Strip"):
            continue
        stem = leaf.removesuffix("_Terrain_Strip")
        field, separator, area = stem.partition("_")
        light = stem + "_Light"
        if not separator or not area or light not in leaves:
            continue
        base = f"/Game/Level/Game/Field/{field}/Layout/"
        if maps.get(leaf) == base + leaf and maps.get(light) == base + light:
            explicit.update({leaf: maps[leaf], light: maps[light]})
    return ",".join(explicit.get(layer, layer) for layer in layers)


def map_folders(scenes, groups, maps):
    """List maps kept outside their region's Layout folder. Rebirth guesses the
    folder from a short name and stays silent when it guesses wrong."""
    names = {n for group in groups.values() for n in group.split(",")}
    names |= {n for fields in scenes.values() for n in fields[3].split(",")}
    folders = {}
    for name in sorted(names):
        if name == "-" or name.startswith("/Game/") or "_Terrain_Grid_" in name or name.endswith("_FarLand"):
            continue
        folder = maps[name].rsplit("/", 1)[0]
        region = name.split("_", 1)[0]
        plain = region[:4].isdigit() and region[4:5] == "-" and region[5:].isalpha() and region[5:].isupper()
        if not plain or folder != f"/Game/Level/Game/Field/{region}/Layout":
            folders.setdefault(folder, []).append(name)
    return [folder + "\t" + ",".join(names) for folder, names in sorted(folders.items())]


SET_PARTS = ("_Terrain", "_Terrain_Strip", "_Light", "_Gimmick", "_Emissive", "_Effect")


def map_volumes(root):
    """List the maps switched by each region's named streaming volumes, and the space each covers."""
    out, spaces = {}, []
    for path in sorted((root / "staging").glob("*.umap")):
        region = out.setdefault(path.stem.removesuffix("_Before"), {})
        names = package_names(path)
        exports = list(package_exports(path, names, lambda s: "StreamingVolume_" in s
                                       or s == "Model" or s.startswith("BrushComponent")))
        parts = {index: (name, data) for index, name, _, data in exports}
        for _, name, suffix, data in exports:
            key = name.partition("StreamingVolume_")[2]
            if not key or key.endswith(("_LowSpec", "_Low")):
                continue
            (size, inside), found = volume_space(data, parts), set()
            # Some volumes also stream assets, so only the first entry tells the array apart.
            for off in range(4, len(data) - 11):
                count, = struct.unpack_from("<I", data, off - 4)
                if not 0 < count <= (len(data) - off) // 12:
                    continue
                refs = list(struct.iter_unpack("<III", data[off:off + count * 12]))
                if all(not num and not tail and i < len(names) and names[i].startswith("/Game/")
                       for i, num, tail in refs):
                    found = {names[i].split(".")[0].rsplit("/", 1)[-1] for i, _, _ in refs}
                    break
            label = volume_label(key.removesuffix("_HighSpec").removeprefix("Env_"))
            # Numbered copies cover more space. Only the plain name can be switched.
            if not suffix:
                region.setdefault(label, set()).update(found)
            if inside:
                spaces.append((path.stem, inside, size, label, found))
    return out, spaces


def volume_space(data, parts):
    """Return a streaming volume's widest half-extent and a test for points inside it."""
    for off in range(3, 8):
        for index, in struct.iter_unpack("<I", data[off:off + (len(data) - off) // 4 * 4]):
            name, brush = parts.get(index, ("", b""))
            if not name.startswith("BrushComponent"):
                continue
            # The header lists the model, then a location, rotation, and scale when they are set.
            if brush[:3] != bytes.fromhex("000466") or brush[3] not in (3, 5, 7):
                return 0, None
            model, shape = parts.get(struct.unpack_from("<I", brush, 4)[0], ("", b""))
            if model != "Model":
                return 0, None
            at = struct.unpack_from("<3f", brush, 12)
            yaw = math.radians(struct.unpack_from("<f", brush, 28)[0]) if brush[3] > 3 else 0
            scale = struct.unpack_from("<3f", brush, 36) if brush[3] == 7 else (1, 1, 1)
            center, extent = struct.unpack_from("<3f", shape, 8), struct.unpack_from("<3f", shape, 20)

            def inside(point):
                x, y, z = (p - a for p, a in zip(point, at))
                turned = x * math.cos(yaw) + y * math.sin(yaw), y * math.cos(yaw) - x * math.sin(yaw), z
                return all(abs(p / s - c) <= e for p, s, c, e in zip(turned, scale, center, extent))
            return max(extent[0] * scale[0], extent[1] * scale[1]), inside
    return 0, None


def track_positions(path):
    """Find where each moving actor or camera spends a scene, in region coordinates."""
    def channel(data, pos):
        # Skip each channel's own header, then read its key times and values.
        for off in range(pos, min(pos + 80, len(data) - 16)):
            size, count = struct.unpack_from("<II", data, off)
            values = off + 8 + 4 * count
            if size == 4 and count and values + 8 + 28 * count <= len(data) \
                    and struct.unpack_from("<II", data, values) == (28, count):
                keys = [struct.unpack_from("<f", data, values + 8 + 28 * i)[0] for i in range(count)]
                return sorted(keys)[count // 2], values + 8 + 28 * count
        return None

    out = []
    for _, _, _, data in package_exports(path, package_names(path), lambda s: s == "MovieScene3DTransformSection"):
        point, pos = [], 8
        while len(point) < 3 and (found := channel(data, pos)):
            point.append(found[0])
            pos = found[1]
        # Hidden and attached actors wait at the origin.
        if len(point) == 3 and max(abs(point[0]), abs(point[1])) > 2000:
            out.append(tuple(point))
    return out


def near(a, b, height=200):
    return abs(a[0] - b[0]) < 1000 and abs(a[1] - b[1]) < 1000 and abs(a[2] - b[2]) < height


def shot_positions(root, scenes):
    return {key: track_positions(root / "constraints" / (key + "_Camera.uasset")) for key in scenes}


def local_times(extra):
    """Name the regional time-of-day maps in a scene's layers, without the shared skies."""
    leaves = (n.rsplit("/", 1)[-1] for n in extra.split(","))
    return {n for n in leaves if "_TimeSet_" in n and not n.startswith("0001-")}


def misfiled_scenes(root, scenes):
    """The game files a few scenes under a neighboring region. Their lighting and the
    position of their shots both point to the region where they take place."""
    shots = shot_positions(root, scenes)
    named = {key for _, key in event_volumes(root)}
    times = {key: local_times(fields[3]) for key, fields in scenes.items()}
    lit = {key: {n.split("_")[0] for n in names} for key, names in times.items()}

    def close(key, other):
        return {p for p in shots[key] if any(near(p, q, 300) for q in shots[other])}

    def home(key, region):
        # Use the version of the place that other scenes there use at the same time of day.
        same = [f[2] for k, f in scenes.items() if k != key and f[1] == region and times[k] & times[key]]
        return Counter(same).most_common(1)[0][0] if same else None

    moves = {}
    for key, (_, location, *_) in scenes.items():
        # A volume named after the scene already lists its place.
        if key in named or not lit[key] or location in lit[key]:
            continue
        # Only trust scenes that are not lit by a different region from their own.
        votes, seen = {}, {}
        for other, fields in scenes.items():
            settled = fields[1] in lit[other] or not lit[other]
            if (settled and (fields[1] == location or home(key, fields[1]))
                    and (found := close(key, other))):
                votes.setdefault(fields[1], []).append(other)
                seen.setdefault(fields[1], set()).update(found)
        region = max(votes, key=lambda r: (len(votes[r]), r == location, len(seen[r])), default=location)
        if region in lit[key] and len(seen[region]) * 4 >= len(shots[key]):
            moves[key] = region, home(key, region)
    return moves


def staged_rooms(paths, location, extra, maps):
    """Name the cut-only rooms in a scene's volume when they are all it shows."""
    if any(n.endswith(SET_PARTS[:2]) for n in extra.split(",")):
        return set()
    # A set that follows the time of day is outdoors, so it still needs its sky.
    outdoors = {n.split("_")[0] for n in local_times(extra)}
    parts = {}
    for path in paths:
        leaf = path.rsplit("/", 1)[-1]
        part = next((s for s in SET_PARTS if leaf.endswith(s)), "")
        if part and "/Layout/" in path and leaf in maps:
            if "/Layout/Cut/" not in path or leaf.split("_")[0] in outdoors | {location}:
                return set()
            parts.setdefault(leaf.removesuffix(part), set()).add(part)
    lit = all("_Light" in found and found & set(SET_PARTS[:2]) for found in parts.values())
    return set(parts) if lit else set()


def scene_volumes(root, scenes, groups, maps):
    """List the visible maps in the volume named after each scene. It can sit in any
    region, because a flashback is often stored with the place it returns to."""
    planned = {line.split("\t")[0] for line in Path("data/cutscene-dependencies.tsv").read_text(encoding="utf8").splitlines()}
    own = {}
    for (_, key), paths in event_volumes(root).items():
        if key in scenes and key not in planned and not staged_rooms(paths, scenes[key][1], scenes[key][3], maps):
            own.setdefault(key, set()).update(path.rsplit("/", 1)[-1] for path in paths)
    out = {}
    for key, levels in own.items():
        _, _, group, extra = scenes[key]
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        levels = {n for n in levels - have if n in maps and "/Layout/" in maps[n]}
        found = {n for n in levels if n.endswith(SET_PARTS)}
        if not local_times(extra):
            found |= {n for n in levels if "_TimeSet_" in n and not n.startswith("0001-")}
        if "0001-WORLD_" not in extra:
            found |= {n for n in levels if n.startswith("0001-WORLD_")}
        if found:
            out[key] = found
    return out


def open_ground(root, scenes, groups, spaces):
    """A scene at the edge of a town can be filed under the land around it, which has
    no ground there. Add the town that the land streams around the scene's shots."""
    out = {}
    towns = [(stem, inside, n) for stem, inside, _, _, levels in spaces for n in levels
             if n != stem and re.fullmatch(r"\d{4}-[A-Z]{5}", n)]
    for key, (_, location, group, extra) in scenes.items():
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        if location == "-" or any(n.endswith("_Terrain_Strip") for n in have):
            continue
        shots = track_positions(root / "constraints" / (key + "_Camera.uasset"))
        for stem, inside, town in towns:
            used = Counter(row[2] for row in scenes.values() if row[1] == town)
            if stem == location and used and sum(map(inside, shots)) * 2 > len(shots):
                levels = {n.rsplit("/", 1)[-1] for n in groups[used.most_common(1)[0][0]].split(",")}
                out.setdefault(key, set()).update(n for n in levels - have if n.endswith(SET_PARTS))
    return out


def open_land(root, scenes, groups, spaces):
    """Open country is split into numbered zones (03Farm, 06Swampside). A scene out there can
    be filed with a single zone, so add every zone the game streams around its shots. Their
    ground ships hidden, and rePoser shows it in maps named by their full path."""
    def zones(levels, location):
        return {n for n in levels if re.fullmatch(location + r"_\d\d[A-Za-z]+_Terrain_Strip", n)
                and "_Low_" not in n}

    def ground(levels):
        # 01 to 07 are the land itself. Grass, trees, and rocks follow in tens.
        return {n for n in levels if n.partition("_")[2][0] == "0"}

    out = {}
    for key, (_, location, group, extra) in scenes.items():
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        if len(ground(zones(have, location))) != 1:
            continue
        shots = track_positions(root / "constraints" / (key + "_Camera.uasset"))
        around = set()
        for stem, inside, _, _, levels in spaces:
            if stem == location and sum(map(inside, shots)) * 2 > len(shots):
                around |= zones(levels, location)
        if len(ground(around)) > 1:
            out[key] = around - have
    return out


def sunless_scenes(root, scenes, volumes, spaces, maps):
    """An underground place ships its own lights and no time of day. When no scene at all is
    filed under it, its scenes are filed under the land above, which would light them by day."""
    filed = {fields[1] for fields in scenes.values()}
    places = {}
    for stem, inside, size, _, levels in spaces:
        for name in levels:
            light = root / (name + "_Light.umap")
            own = {n for n in volumes.get(name, {}).get(volume_label(name), ())
                   if n in maps and n.startswith(name + "_") and n.endswith(SET_PARTS)}
            if (name != stem and name not in filed and own and light.exists()
                    and not any(n.startswith(name + "_") and "_TimeSet_" in n for n in maps)
                    and {"PrecomputedLightEnvironmentActor", "PostProcessVolume"} <= set(package_names(light))):
                places.setdefault(stem, []).append((size, name, inside, own))
    out = {}
    for key, (_, location, _, extra) in scenes.items():
        if location not in places or local_times(extra):
            continue
        shots = track_positions(root / "constraints" / (key + "_Camera.uasset"))
        found = [(size, name, own) for size, name, inside, own in places[location]
                 if sum(map(inside, shots)) * 2 > len(shots)]
        if found:
            _, name, own = min(found, key=lambda place: place[:2])
            out[key] = name, ",".join(sorted(own))
    return out


def empty_scenes(root, scenes, groups, spaces):
    """Find scenes that play inside their region's rooms while no ground there is loaded.
    Name the smallest room around each, and the nearest version of the region that has it."""
    planned = {line.split("\t")[0] for line in Path("data/cutscene-dependencies.tsv").read_text(encoding="utf8").splitlines()}
    named = {key for _, key in event_volumes(root)}

    def ground(levels):
        return {n for n in levels if n.endswith(SET_PARTS[:2]) and "_Water_" not in n}

    out = {}
    for key, (bank, location, group, extra) in scenes.items():
        shots = track_positions(root / "constraints" / (key + "_Camera.uasset"))
        if not shots or key in planned or key in named:
            continue
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        rooms = [(size, label, ground(levels)) for stem, inside, size, label, levels in spaces
                 if stem.removesuffix("_Before") == location and ground(levels) and sum(map(inside, shots)) * 2 > len(shots)]
        if not rooms or any(levels & have for _, _, levels in rooms):
            continue
        size, label, levels = min(rooms, key=lambda room: room[:2])
        number = int(key.rsplit("_", 1)[-1])
        near_by = [(abs(int(other.rsplit("_", 1)[-1]) - number), other, row[2]) for other, row in scenes.items()
                   if row[0] == bank and row[1] == location
                   and levels <= {n.rsplit("/", 1)[-1] for n in groups[row[2]].split(",")}]
        out[key] = size, label, min(near_by)[2] if near_by else None
    return out


def shared_rooms(root, scenes, groups, spaces):
    """Some scenes play in another region's room without naming it. Borrow the room
    when the cast stands inside it, in the same spot as a scene that loads it."""
    def leaves(key):
        return {n.rsplit("/", 1)[-1] for n in (groups[scenes[key][2]] + "," + scenes[key][3]).split(",")}

    casts = {key: track_positions(root / "constraints" / (key + "_Character.uasset")) for key in scenes}
    rooms = {}
    for key, points in casts.items():
        for stem, inside, size, _, levels in spaces:
            region = stem.removesuffix("_Before")
            # A place can also restage a memory from elsewhere, which is not its own room.
            levels = {n for n in levels if n.startswith(region + "_")}
            if size > 25000 or not levels:
                continue
            if points and region[0] == scenes[key][1][0] and region != scenes[key][1] \
                    and sum(map(inside, points)) * 2 > len(points):
                rooms.setdefault((key, region), {}).setdefault(stem, set()).update(levels)
    loaded = {key: {n.split("_")[0] for n in leaves(key) if n.endswith(("_Terrain", "_Terrain_Strip"))} for key in scenes}
    added = {}
    while True:
        found = None
        for (key, region), choices in rooms.items():
            if (key, region) in added:
                continue
            neighbors = (other for other in scenes if other != key and casts[other]
                         and (region in loaded[other] or (other, region) in added))
            if any(near(a, b) for other in neighbors for a in casts[key] for b in casts[other]):
                found = key, region
                before = any("_Before_" in n for n in leaves(key))
                added[found] = choices.get(region + "_Before" if before else region) or next(iter(choices.values()))
        if not found:
            break
    # Scenes in the same room need the same set, including the lights around it.
    for (key, region), levels in added.items():
        for (other, area), more in added.items():
            if area == region and more is not levels and any(near(a, b) for a in casts[key] for b in casts[other]):
                levels = added[key, region] = levels | more
    out = {}
    for (key, _), levels in added.items():
        have = leaves(key)
        if any(n.endswith(("_Terrain", "_Terrain_Strip")) for n in levels - have):
            out.setdefault(key, set()).update(levels - have)
    return out


def place_names(label, location, volumes, maps, key):
    """Match a switch that names a place loosely, or one with no volume of its own."""
    def plain(name):
        return re.sub(r"[^a-z0-9]", "", name.lower().replace("tiffa", "tifa"))

    region = label[:10] if re.match(r"\d{4}-[A-Z]{5}_", label) else location
    name = volume_label(label).removeprefix(region[5:] + "_").removeprefix(region[5:])
    area = f"{region}_{name}"
    # One label numbers the room as well as the cut, unlike its volume.
    single = re.sub(r"\d+(?=_CUT)", "", area)
    for stem in dict.fromkeys((area, single, area.removesuffix("_Terrain"), area.rpartition("_")[0])):
        short = stem.partition("_")[2]
        if not short:
            break
        found = [levels for other, levels in volumes.get(region, {}).items() if plain(other) == plain(short)]
        if len(found) == 1:
            return found[0]
        found = {n for n in maps if n.startswith(region + "_") and "_Low" not in n
                 and plain(n) in {plain(stem + part) for part in SET_PARTS}}
        if any(n.endswith(("_Terrain", "_Terrain_Strip")) for n in found):
            # A set can carry its own lighting for one scene.
            own = f"{stem}_EV{key.rsplit('_', 1)[-1]}_Light"
            return (found - {stem + "_Light"}) | {own} if own in maps else found
    return set()


def volume_label(name):
    return name[5:] if name[:4].isdigit() and name[4:5] == "-" else name


def fixed_lighting(root, scenes, groups, volumes, maps):
    """Some places never change with the time of day, so their scenes name no sky. Return the
    lights the game streams throughout such a place, with the sky made for it."""
    switched = {region for region, lists in time_switches(root).items() if lists}
    out = {}
    for key, (_, location, group, extra) in scenes.items():
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        skies = [n for n in maps if n.startswith(f"0001-WORLD_{location.partition('-')[2]}_") and "_Low" not in n]
        if location in switched or len(skies) != 1 or any(n.startswith("0001-WORLD_") for n in have):
            continue
        streamed = set().union(*volumes.get(location, {}).values())
        fixed = {n for n in streamed if "_TimeSet_" in n and n.split("_")[0] == location}
        if fixed:
            lights = {n for n in streamed if n.endswith("_Light") and n.split("_")[0] == location}
            out[key] = [exact_path(n, maps) for n in sorted(fixed | lights) + skies if n in maps and n not in have]
    return out


def scene_maps(root, scenes, groups, maps, banks):
    """Follow each scene's volume switches where a region ships several versions of a place."""
    volumes, spaces = map_volumes(root)
    moves = misfiled_scenes(root, scenes)
    for key, (region, group) in moves.items():
        scenes[key][1:3] = region, group
    everywhere = {}
    for region in volumes.values():
        for label, levels in region.items():
            everywhere.setdefault(label, []).append(levels)

    def terrain(levels):
        return {n for n in levels if n.endswith(SET_PARTS[:2])}

    def place(name):
        return re.sub(r"BeforeFire|Before|Broken|(?<=_)\d+_?", "", name)

    switches, names_of = {}, {}
    for key, (bank, *_) in scenes.items():
        row = banks[bank].get(key, {})
        labels = row.get("DebugStreamVolLabelList_Array") or []
        states = row.get("DebugStreamVolStatusList_Array") or []
        switches[key] = {volume_label(n): state for n, state in zip(labels, states) if n}
        names_of[key] = {volume_label(n): n for n in labels if n}
    # A scene that turns on one version and turns off another shows which one is the default.
    versions = set()
    for key, switch in switches.items():
        location = scenes[key][1]
        local = volumes.get(location, {})
        for on, off in ((a, b) for a in switch for b in switch if switch[a] and not switch[b]):
            a, b = terrain(local.get(on, set())), terrain(local.get(off, set()))
            if {place(n) for n in a - b} & {place(n) for n in b - a}:
                versions.add((location, on, off))
    numbers = {names: index for index, names in groups.items()}
    for key, (region, names) in sunless_scenes(root, scenes, volumes, spaces, maps).items():
        if names not in numbers:
            numbers[names] = str(max(map(int, groups)) + 1)
            groups[numbers[names]] = names
        # Without a sky of its own, the save's sun would shine through the ground. Use the
        # one that other underground scenes in this area name.
        under = Counter(sky for bank in banks.values() for row in bank.values()
                        if row.get("BaseTransformId", "")[:2] == region[:2]
                        and "Under" in row.get("DebugSkyVolumeLabel", "")
                        and (sky := "0001-WORLD_" + row.get("DebugSkySwitchLabel", "")) in maps)
        scenes[key][1:3] = moves[key] = region, numbers[names]
        if under:
            scenes[key][3] = maps[under.most_common(1)[0][0]]
    changed = len(moves)
    for key, (bank, location, group, extra) in list(scenes.items()):
        local = volumes.get(location, {})
        switch = dict(switches[key])
        layers = groups[group].split(",")
        have = {n.rsplit("/", 1)[-1] for n in layers + extra.split(",")}
        # A flashback can cut to another town. Its own volume and lighting both name it.
        row = banks[bank].get(key, {})
        times = {volume_label(n) for n in row.get("DebugTimeSetSwitchLabelList_Array") or [] if n}
        for region in {n.split("_")[0] for n in local.get(key, ())} - {location}:
            homes = {f[2] for f in scenes.values() if f[1] == region}
            if (region + "_Terrain_Strip" in local[key] and len(homes) == 1 and len(times) == 1
                    and all(t.startswith(volume_label(region) + "_TimeSet_") for t in times)):
                time = [n for n in maps if volume_label(n) in times]
                kept = [n for n in extra.split(",") if "0001-WORLD_" in n]
                scenes[key] = [bank, region, homes.pop(), ",".join(time + kept)]
                changed += 1
                break
        if scenes[key][1] != location:
            continue
        for special, default in sorted((s, d) for region, s, d in versions if region == location):
            others = set().union(*(terrain(local[s]) for r, s, _ in versions if r == location and s != default))
            if special not in switches[key] and (terrain(local[default]) - others) & have:
                switch[special] = 0
                switch.setdefault(default, 1)
        on = set().union(*(local.get(n, set()) for n, state in switch.items() if state))
        off = set().union(*(terrain(local.get(n, set())) for n, state in switch.items() if not state))
        names = ",".join(n for n in layers if n.rsplit("/", 1)[-1] not in off - on)
        if names != groups[group]:
            if names not in numbers:
                numbers[names] = str(max(map(int, groups)) + 1)
                groups[numbers[names]] = names
            group = numbers[names]
        added = []
        for label, state in switches[key].items():
            found = [local[label]] if label in local else everywhere.get(label, [])
            if not found:
                found = [place_names(names_of[key][label], location, volumes, maps, key)]
            # Skip lights and props for ground that is already there. A set without ground stands alone.
            # A scene that names a room but no lighting still relies on that room's own lights.
            if state and len(found) == 1:
                ground = terrain(found[0])
                if ground - have or not ground:
                    wanted = {n for n in found[0] if n.endswith(SET_PARTS)}
                elif not times and not row.get("DebugSkySwitchLabel"):
                    # One switch can cover several rooms. Light only the room the shots are in.
                    shots = track_positions(root / "constraints" / (key + "_Camera.uasset"))
                    wanted = {n for n in (re.sub("_Terrain(_Strip)?$", "_Light", g) for g in ground)
                              if any(n in levels and len(terrain(levels)) < 2 and sum(map(inside, shots)) * 2 > len(shots)
                                     for _, inside, _, _, levels in spaces)}
                else:
                    continue
                added += [n for n in sorted(wanted) if n in maps and "/Layout/" in maps[n]
                          and n not in have and n not in added]
        if group != scenes[key][2] or added:
            changed += key not in moves
            scenes[key] = [bank, location, group, ",".join([n for n in extra.split(",") if n != "-"] + added) or "-"]
    for find, source in ((scene_volumes, maps), (shared_rooms, spaces), (open_ground, spaces)):
        for key, levels in find(root, scenes, groups, source).items():
            bank, location, group, extra = scenes[key]
            added = [exact_path(n, maps) for n in sorted(levels)
                     if n in maps and "/Layout/" in maps[n]
                     and (find is not shared_rooms or n.endswith(SET_PARTS))]
            scenes[key] = [bank, location, group, ",".join([n for n in extra.split(",") if n != "-"] + added)]
            changed += 1
    for key, levels in open_land(root, scenes, groups, spaces).items():
        added = [maps[n] for n in sorted(levels) if n in maps]
        scenes[key][3] = ",".join([n for n in scenes[key][3].split(",") if n != "-"] + added)
        changed += 1
    for key, (size, label, group) in empty_scenes(root, scenes, groups, spaces).items():
        bank, location, own, extra = scenes[key]
        if group:
            scenes[key][2] = group
        elif size <= 25000:
            added = [exact_path(n, maps) for n in sorted(volumes[location].get(label, ()))
                     if n in maps and (n.endswith(SET_PARTS) or "_TimeSet_" in n and not local_times(extra))]
            scenes[key] = [bank, location, own, ",".join([n for n in extra.split(",") if n != "-"] + added) or "-"]
        else:
            continue
        changed += 1
    for key, added in fixed_lighting(root, scenes, groups, volumes, maps).items():
        scenes[key][3] = ",".join([n for n in scenes[key][3].split(",") if n != "-"] + added) or "-"
        changed += 1
    # Roche's fight takes place on the mountainside beside the town. Nothing in the game's
    # data sets it apart from scenes in the town itself, so it is listed by hand.
    for key in ("EV_NIBLE_8410", "EV_NIBLE_8420", "EV_NIBLE_8490"):
        bank, location, group, extra = scenes[key]
        have = {n.rsplit("/", 1)[-1] for n in (groups[group] + "," + extra).split(",")}
        added = [n for n in sorted(terrain(volumes["2660-NIBLM"]["NIBLM_Wild_Terrain"]) - have) if n in maps]
        scenes[key] = [bank, location, group, ",".join([extra] + added)]
        changed += bool(added)
    print(changed, "scenes follow their volume switches")


def exact_path(name, maps):
    """Spell out the lighting maps kept in folders of their own."""
    lighting = name in maps and (name.startswith("0001-") or "_TimeSet_" in name)
    return maps[name] if lighting and "/Layout/" in maps[name] and maps[name].rsplit("/", 2)[1] != "Layout" else name


def time_layer(label, maps):
    """Match a time-of-day label to its installed map, despite slips in the number or name."""
    label = label.strip()
    if label in maps:
        return label
    # NIBLM_Cave_Before_TimeSet_Day ships as NIBLM_Before_TimeSet_DayCave.
    place = re.fullmatch(r"(\d{4}-[A-Z]+)_([A-Za-z]+)((?:_Before)?_TimeSet_[A-Za-z]+)", label)
    if place and place[1] + place[3] + place[2] in maps:
        return place[1] + place[3] + place[2]
    number, _, name = label.partition("-") if label[:4].isdigit() else ("", "", label)
    found = [n for n in maps if volume_label(n) == name]
    if not found and number and "_" in name:
        found = [n for n in maps if n.startswith(number + "-") and n.partition("_")[2] == name.partition("_")[2]]
    return found[0] if len(found) == 1 else ""


def time_layers(row, have, maps):
    """List the local lighting a scene asks for in the regions it loads."""
    def zone(name):
        return name.partition("_TimeSet_")[0]

    regions = {n.split("_")[0] for n in have if "_Terrain_Grid_" not in n and not n.endswith("_FarLand")}
    zones = {zone(n) for n in have if "_TimeSet_" in n}
    found = [time_layer(n, maps) for n in row.get("DebugTimeSetSwitchLabelList_Array") or []]
    return [n for n in dict.fromkeys(found) if "_TimeSet_" in n and n not in have
            and n.split("_")[0] in regions and zone(n) not in zones]


def time_switches(root):
    """List the lighting maps each region's time-of-day switch loads together. A label names
    one list. The list without a label, or labeled None, applies when nothing is switched."""
    out = {}
    for path in sorted((root / "staging").glob("*.umap")):
        names = package_names(path)
        lists = out.setdefault(path.stem.removesuffix("_Before"), [])
        for _, _, _, data in package_exports(path, names, lambda s: "SwitchVolume" in s):
            off = 12
            while off < len(data) - 11:
                count, = struct.unpack_from("<I", data, off - 4)
                refs = (list(struct.iter_unpack("<III", data[off:off + count * 12]))
                        if 0 < count <= (len(data) - off) // 12 else [])
                if not refs or any(num or tail or i >= len(names) or not names[i].startswith("/Game/")
                                   for i, num, tail in refs):
                    off += 1
                    continue
                index, number = struct.unpack_from("<II", data, off - 12)
                labeled = index < len(names) and not number and not names[index].startswith("/Game/")
                levels = [names[i].split(".")[0].rsplit("/", 1)[-1] for i, _, _ in refs]
                levels = [n for n in dict.fromkeys(levels) if "_TimeSet_" in n]
                if levels and not any(n.endswith("_Low") for n in levels):
                    lists.append((not labeled or names[index].endswith("_None"), levels))
                off += count * 12
    return out


def time_companions(name, switches, maps):
    """A switch label names one lighting map, but the switch loads its whole list. Where
    several lists hold that map, only add what they agree on."""
    region = name.split("_")[0]
    lists = [levels for _, levels in switches.get(region, ()) if name in levels]
    return [n for n in (lists[0] if lists else ()) if n != name and n in maps
            and n.split("_")[0] == region and all(n in levels for levels in lists)]


def default_time(location, families, switches, maps, skies):
    """Return the lighting a region uses when its scenes switch nothing. Towns are numbered
    after the open area around them (1350 lies within 1300), which has a switch of its own."""
    area = location[:2] + "00-"
    around = [r for r in switches if r.startswith(area) and r != location]
    nearby = set().union(*(found for r, found in families.items() if r[:2] == location[:2]))
    found = []
    for region in (location, *around):
        levels = dict.fromkeys(n for default, names in switches.get(region, ()) if default for n in names
                               if n in maps and n.split("_")[0] == region)
        if region == location and not levels:
            return []
        found += levels
    # Boss phases share the switch, but only a time of day has a sky to match.
    sky = [(time, "0001-WORLD_" + family.partition("_")[2] + "Sky_" + time)
           for family in families.get(location) or nearby
           for time in {n.rpartition("_")[2] for n in found}]
    sky = [(time, name) for time, name in sky if name in skies.values()]
    if len(sky) != 1:
        return []
    (time, name), = sky
    return [n for n in found if n.endswith("_" + time)] + [maps[name]]


def sky_time(sky, location, switches, maps):
    """Match a sky to the local lighting for the same time of day. Without it, the sky's
    reflection floods rooms and caves. A sky can also name a place or weather
    (DayMaze, DayStorm) or be a variant (Day4050) of the default time."""
    time = sky.rpartition("Sky_")[2]
    own = [(default, n) for default, names in switches.get(location, ()) for n in names
           if n in maps and n.split("_")[0] == location]
    exact = {n for _, n in own if n.partition("_TimeSet_")[2] == time}
    special = {n for _, n in own if time.endswith(n.partition("_TimeSet_")[2])}
    usual = {n for default, n in own if default and time.startswith(n.partition("_TimeSet_")[2])}
    found = exact or special or usual
    if len(found) > 1:
        # A flashback's sky (Before_MountSky_Day) goes with the flashback's own lighting.
        era = "_Before_" if "_Before_" in sky else "_TimeSet_"
        found = {n for n in found if n.startswith(location + era)}
    return sorted(found) if time and len(found) == 1 else []


TIMES_OF_DAY = {"Morning", "Day", "Sunset", "Night"}


def neighbor_sky(key, location, usual, scenes, rows, skies):
    """Scenes that name no sky follow the nearest one in the story, if that one swaps the
    region's usual sky for a place or weather of its own (IslandSky_DayMaze)."""
    def order(name):
        return rows.get(name, {}).get("DebugProgress", 0), int(name.rpartition("_")[2])
    family = usual.rpartition("Sky_")[0]
    progress, number = order(key)
    named = []
    for other, (_, place, _, _) in scenes.items():
        sky = sky_layer(rows.get(other, {}).get("DebugSkySwitchLabel", ""), skies) if place == location else ""
        if sky and sky.rpartition("Sky_")[0] == family:
            at, index = order(other)
            named.append((abs(at - progress), abs(index - number), sky))
    sky = min(named)[2] if named and progress else ""
    return sky if sky.rpartition("Sky_")[2] not in TIMES_OF_DAY else ""


# These scenes take place in rooms that carry their own lighting.
ROOM_MODES = {"interior", "ambient", "arena"}


def lighting_plan(root, scenes, skies, maps, groups):
    """Use authored sky switches only when the matching world layer ships with the game."""
    banks = {}
    updates, families = {}, {}
    for key, (bank, location, _, _) in scenes.items():
        if bank not in banks:
            banks[bank] = dict(table(root / f"{bank}-CutSceneList.uasset"))
        row = banks[bank].get(key, {})
        if row.get("DebugSkyVolumeLabel"):
            families.setdefault(location, set()).add(row["DebugSkyVolumeLabel"])
    scene_maps(root, scenes, groups, maps, banks)
    switches = time_switches(root)
    rows = {key: banks.get(bank, {}).get(key, {}) for key, (bank, _, _, _) in scenes.items()}
    modes = dict(line.split("\t")[:2] for line in
                 Path("data/cutscene-dependencies.tsv").read_text(encoding="utf8").splitlines() if "\t" in line)
    for key, (bank, location, group, extra) in scenes.items():
        if bank not in banks:
            banks[bank] = dict(table(root / f"{bank}-CutSceneList.uasset"))
        row = banks[bank].get(key, {})
        layers = [s for s in extra.split(",") if s != "-"]
        existing = next((s for s in layers if "0001-WORLD_" in s), "")
        sky = sky_layer(row.get("DebugSkySwitchLabel", ""), skies) or existing.split("/")[-1]
        # Offshore scenes without a switch inherit their location's sky family.
        # Require exactly one non-night pair of sky and local time layers.
        if not sky and location + "_Sea_Terrain_Strip" in groups[group].split(",") and "_TimeSet_" not in extra:
            pairs = []
            for family in families.get(location, set()):
                prefix = "0001-WORLD_" + family + "_"
                for layer in skies.values():
                    if layer.startswith(prefix):
                        suffix = layer[len(prefix):]
                        local = location + "_TimeSet_" + suffix
                        if "night" not in suffix.lower() and local in maps:
                            pairs.append((layer, local))
            if len(pairs) == 1:
                sky, local = pairs[0]
                layers.append(local)
        layers += time_layers(row, {s.rsplit("/", 1)[-1] for s in groups[group].split(",") + layers}, maps)
        if not sky and not local_times(",".join(layers)) and modes.get(key, "-") not in ROOM_MODES:
            usual = default_time(location, families, switches, maps, skies)
            near = usual and neighbor_sky(key, location, usual[-1].rsplit("/", 1)[-1], scenes, rows, skies)
            local = near and sky_time(near, location, switches, maps)
            layers += local or usual
            sky = near if local else sky
        elif sky and not local_times(",".join(layers)) and modes.get(key, "-") not in ROOM_MODES:
            layers += sky_time(sky, location, switches, maps)
        loaded = {s.rsplit("/", 1)[-1] for s in layers}
        for name in sorted(local_times(",".join(layers))):
            layers += [n for n in time_companions(name, switches, maps) if n not in loaded and n not in layers]
        # Variant maps under a nested layout folder can resolve by short name
        # without ever joining the visible world. Use their exact package paths.
        layers = [exact_path(s, maps) for s in layers]
        if sky in maps:
            layers = [s for s in layers if s != existing] + [maps[sky]]
        updates[key] = "\t".join([key, bank, location, group, ",".join(layers) or "-"])
    sky_count = sum("0001-WORLD_" in line for line in updates.values())
    for index, group in groups.items():
        updates["@" + index] = "@" + index + "\t" + layout_packages(group, maps)
    lines = [line for line in Path("data/cutscene-levels.tsv").read_text(encoding="utf8").splitlines()
             if not line.startswith("/Game/")]
    known = {line.split("\t")[0] for line in lines}
    # Scenes refer back to a group, so new groups follow the existing ones.
    last = max(i for i, line in enumerate(lines) if line.startswith("@")) + 1
    lines[last:last] = [key for key in updates if key not in known]
    with (root / "cutscene-levels.tsv").open("w", encoding="utf8", newline="") as out:
        for line in lines + map_folders(scenes, groups, maps):
            print(updates.get(line.split("\t")[0], line), file=out)
    print(sky_count, "resolved sky layers in candidate manifest")


def interior_lighting(root, row, bank, location, cuts, maps, skies):
    """Keep the room's bake, resolving only missing reflection and fixture sources."""
    def lighting_names(stem):
        return set(package_names(root / (stem + "_Light.umap"))) if stem + "_Light" in maps else set()

    room = set().union(*(lighting_names(stem) for stem in cuts))
    if "PrecomputedLightEnvironmentActor" not in room or room.intersection(
            {"SphereReflectionCapture", "BoxReflectionCapture", "SkyLight"}):
        return "interior", []

    layers = []
    # Flashbacks can omit the parent's switch. Only inherit a single unambiguous
    # switch in the same bank, chapter segment, and coordinate system.
    label = row.get("DebugSkySwitchLabel")
    chapter = row.get("DebugChapterID")
    if not label and chapter and row.get("BaseTransformId") == location:
        choices = {other["DebugSkySwitchLabel"].strip() for other in bank.values()
                   if other.get("DebugChapterID") == chapter and other.get("BaseTransformId") == location
                   and other.get("DebugSkySwitchLabel")}
        if len(choices) == 1:
            label, = choices
    sky = sky_layer((label or "").strip(), skies)
    if sky in maps and "SphereReflectionCapture" in package_names(root / (sky + ".umap")):
        layers.append(maps[sky])

    # Shared models are candidates only. Playback checks the actual positions
    # before enabling any point lights from the field.
    parent = lighting_names(location)
    fixtures = {path for path in room & parent if "/Model/Light_" in path}
    if fixtures and "PointLight" in parent and location not in cuts:
        layers.append(maps[location + "_Light"])
    return "ambient", layers


def package_exports(path, names, select):
    """Read named exports in IoStore serialization order, including numbered FNames."""
    data = path.read_bytes()
    start, commands, graph, graph_size = struct.unpack_from("<4I", data, 44)
    count, remainder = divmod(commands - start, 72)
    first = graph - 16 * count
    pos = graph + graph_size
    if remainder or first < commands or pos > len(data):
        raise ValueError(f"Unsupported export table in {path}")
    for index, kind in struct.iter_unpack("<II", data[first:graph]):
        if kind != 1:
            continue
        if index >= count:
            raise ValueError(f"Invalid export in {path}")
        size, idx, suffix = struct.unpack_from("<QII", data, start + 72 * index + 8)
        if pos + size > len(data):
            raise ValueError(f"Truncated export in {path}")
        if idx < len(names) and select(names[idx]):
            yield index+1, names[idx], suffix, data[pos:pos + size]
        pos += size


def event_volumes(root):
    """Read the first soft-world array of named event streaming volumes."""
    out = {}
    for path in sorted((root / "staging").glob("*.umap")):
        names = package_names(path)
        for _, name, suffix, data in package_exports(path, names, lambda s: "-StreamingVolume_EV_" in s):
            if suffix:
                name += f"_{suffix - 1}"
            key = name.partition("-StreamingVolume_")[2]
            if len(key.split("_")) != 3 or not key.split("_")[-1].isdigit():
                continue
            # Soft references use a package FName, a zero instance, and an empty subpath.
            for off in range(4, len(data) - 11):
                idx, number, sub = struct.unpack_from("<III", data, off)
                if number or sub or idx >= len(names) or not names[idx].startswith("/Game/Level/"):
                    continue
                count = struct.unpack_from("<I", data, off - 4)[0]
                if not 0 < count <= (len(data) - off) // 12:
                    continue
                refs = list(struct.iter_unpack("<III", data[off:off + count * 12]))
                if all(not num and not tail and i < len(names) and names[i].startswith("/Game/Level/")
                       for i, num, tail in refs):
                    out[path.stem, key] = [names[i].split(".")[0] for i, _, _ in refs]
                    break
    return out


def resolve_dependencies(root, scenes, groups, maps, packages):
    """Generate only dependencies supported by the installed cutscene tables and map names."""
    volumes = event_volumes(root)
    props = {}
    for stem, path in maps.items():
        if "/Layout/" in path and stem.endswith("_Gimmick"):
            for binding in package_names(root / (stem + ".umap")):
                if binding.startswith("EV_"):
                    props.setdefault(binding, set()).add(stem.removesuffix("_Gimmick"))
    banks = {}
    skies = {stem.lower(): stem for stem, path in maps.items() if "/0001-WORLD/Layout/Lighting/" in path}
    resolved = ["# Scene\tMode\tPackages"]
    bindings = ["Scene\tBinding\tMap"]
    review = ["Scene\tMatching sets\tMatched bindings\tTotal bindings"]
    for key, (bank, location, group, extra) in sorted(scenes.items()):
        if bank not in banks:
            banks[bank] = dict(table(root / f"{bank}-CutSceneList.uasset"))
        row = banks[bank].get(key)
        if row is None:
            # Only synthesize records for catalog scenes with their own cooked packs.
            region = bank.lower()
            base = f"/game/cut/game/{region}/{key.lower()}/"
            required = [key, key+"_Character", key+"_Camera", "IDTable/"+key+"_IDTable",
                        "IDTable/Build/"+key+"_IDTable__Pack", "Motion/Build/"+key+"_Body__Pack"]
            if (bank != "Resident" and location != "-" and
                    f"/game/level/game/field/{region}/cut/{key.lower()}" in packages and
                    all(base + part.lower() in packages for part in required)):
                resolved.append(f"{key}\tsupplement\t-")
            continue
        ids = root / f"IDTable-{key}_IDTable.uasset"
        accessors = {v[4] for _, v in read_cast(ids) if (v[4] or "").startswith(key+"_")} if ids.exists() else set()
        labels = row.get("DebugStreamVolLabelList_Array", [])
        layers = []
        mode = "overlay"
        candidates = set().union(*(props.get(b, set()) for b in accessors))
        cuts = {s for s in candidates if "/Layout/Cut/" in maps[s+"_Gimmick"]}
        # Without its own props, a scene can still name a private room in its volume.
        if not candidates:
            for (_, event), paths in volumes.items():
                if event == key:
                    cuts |= staged_rooms(paths, location, extra, maps)
            candidates = set(cuts)
            accessors = set() if cuts else accessors
        if cuts:
            # A scene may bind different props in different rooms. Require a unique
            # source per binding, rather than a single room for the entire scene.
            matched = {b for b in accessors if len(props.get(b, ())) == 1}
            if matched != accessors:
                review.append(f"{key}\t{','.join(sorted(candidates))}\t{len(matched)}\t{len(accessors)}")
                continue
            base = set((groups[group]+","+extra).split(","))
            for binding in sorted(matched):
                stem, = props[binding]
                bindings.append(f"{key}\t{binding}\t{maps[stem+'_Gimmick']}")
            for stem in sorted(candidates):
                if stem not in cuts:
                    if stem+"_Gimmick" not in base:
                        layers.append(maps[stem+"_Gimmick"])
                    continue
                terrain = maps.get(stem+"_Terrain") or maps.get(stem+"_Terrain_Strip")
                if terrain:
                    layers.append(terrain)
                for suffix in ("_Light", "_Gimmick", "_Emissive", "_Effect"):
                    # A standalone prop can be shared by exterior and interior events.
                    # Keep field daylight unless a set, shared layout binding, or
                    # explicit time-of-day layer also calls for staged lighting.
                    if (suffix == "_Light" and not terrain and not candidates - cuts
                            and "_TimeSet_" not in extra):
                        continue
                    if stem+suffix in maps:
                        layers.append(maps[stem+suffix])
                if terrain and stem+"_Light" in maps and not stem.startswith(location+"_"):
                    mode = "interior"
            if mode == "interior":
                mode, lighting = interior_lighting(root, row, banks[bank], location, cuts, maps, skies)
                layers.extend(lighting)
        # A field event can supply a whole landscape without a prop or a
        # DebugStreamVolLabel. Only take a matching set of local visual layers.
        if not layers:
            volume = volumes.get((location, key), ())
            local = {p.rsplit("/", 1)[-1]: p for p in volume if "/Layout/Cut/" in p
                     and p.rsplit("/", 1)[-1].startswith(location + "_") and p.lower() in packages}
            for leaf in sorted(local):
                if not leaf.endswith("_Terrain_Strip"):
                    continue
                stem = leaf.removesuffix("_Terrain_Strip")
                if stem + "_Light" in local:
                    layers.extend(local[stem + suffix] for suffix in
                                  ("_Terrain_Strip", "_Light", "_Emissive", "_Effect", "_Gimmick")
                                  if stem + suffix in local)
        # Use the authored volume, including its night sky, only for a complete arena.
        for stem in labels:
            if not stem.startswith(location+"_") or not stem.endswith("_BOSSBattle"):
                continue
            names = [stem+s for s in ("_Terrain_Strip", "_Light", "_Effect", "_Gimmick")]
            if not all(n in maps for n in names) or names[0] not in groups[group].split(","):
                continue
            cut = location+"_EV"+key.split("_")[1]+"_Light"
            sky = "0001-WORLD_"+row.get("DebugSkySwitchLabel", "")
            names.extend(n for n in (cut, sky) if n in maps)
            layers.extend(maps[n] for n in names)
            mode = "arena"
            break
        if layers:
            resolved.append(f"{key}\t{mode}\t{','.join(dict.fromkeys(layers))}")
    for name, lines in (("cutscene-dependencies.tsv", resolved), ("binding-review.tsv", review),
                        ("binding-sources.tsv", bindings)):
        (root / name).write_text("\n".join(lines)+"\n", encoding="utf8")
    print(len(resolved)-1, "resolved plans and", len(review)-1, "sets for review")


def constraint_keys(path):
    """Read Rebirth's Clip_Constraint event arrays without evaluating any other tracks."""
    names = package_names(path)
    wanted = {"MovieScene", "MovieSceneEndEventSection"}
    movie = False
    for _, kind, _, data in package_exports(path, names, wanted.__contains__):
        if kind == "MovieScene":
            # The cooked timeline starts at zero with 24,000 ticks per second.
            if data[-42:-37] != bytes.fromhex("0100000000") or data[-32:-20] != bytes.fromhex("0003c05d000000031e000000"):
                raise ValueError(f"Unsupported constraint timeline in {path}")
            movie = True
            continue
        if data[:6] != bytes.fromhex("01020f030005") or "/Game/Cut/Clips/Clip_Constraint" not in names:
            raise ValueError(f"Unsupported constraint section in {path}")
        count, = struct.unpack_from("<I", data, 6)
        pos = 14 + count * 4
        if pos > len(data) or struct.unpack_from("<I", data, pos-4)[0] != count:
            raise ValueError(f"Invalid constraint key count in {path}")
        for tick, in struct.iter_unpack("<i", data[10:pos-4]):
            size, = struct.unpack_from("<I", data, pos+15)
            payload = data[pos+19:pos+19+size]
            pos += 19+size
            if len(payload) != size or payload[:4] != bytes.fromhex("d4c3b2a1"):
                raise ValueError(f"Invalid clip payload in {path}")
            fields = []
            for part in (b"ActorName_", b"ParentName_", b"SocketName_"):
                at = payload.index(b"NameProperty\0", payload.index(part)) + 22
                length, = struct.unpack_from("<I", payload, at)
                value = payload[at+4:at+4+length]
                if not value.endswith(b"\0") or not value[:-1].replace(b"_", b"").replace(b" ", b"").isalnum():
                    raise ValueError(f"Invalid attachment name in {path}")
                fields.append(value[:-1].decode("ascii"))
            detach = payload[payload.index(b"BoolProperty\0", payload.index(b"Detach_"))+21]
            if detach not in (0, 1) or bool(detach) != (fields[2] == "None") or tick < 0 or tick % 800:
                raise ValueError(f"Unsupported attachment key in {path}")
            yield tick // 800, *fields
        if pos + 20 != len(data):
            raise ValueError(f"Invalid constraint section size in {path}")
    if not movie:
        raise ValueError(f"No constraint timeline in {path}")


def clip_events(path):
    """Yield each frame and clip payload fired by a cooked event sequence."""
    names = package_names(path)
    movie = False
    for _, kind, _, data in package_exports(path, names, {"MovieScene", "MovieSceneEndEventSection"}.__contains__):
        if kind == "MovieScene":
            if data[-42:-37] != bytes.fromhex("0100000000") or data[-32:-20] != bytes.fromhex("0003c05d000000031e000000"):
                raise ValueError(f"Unsupported event timeline in {path}")
            movie = True
            continue
        if data[:6] == bytes.fromhex("01020f030005"):
            start = 6
        elif data[:8] == bytes.fromhex("010201020d030005"):
            start = 8
        elif data[:2] == bytes.fromhex("1103") and len(data) == 22:
            continue  # No events
        else:
            raise ValueError(f"Unsupported event section in {path}")
        count, = struct.unpack_from("<I", data, start)
        pos = start + 8 + count * 4
        if pos > len(data) or struct.unpack_from("<I", data, pos-4)[0] != count:
            raise ValueError(f"Invalid event key count in {path}")
        for tick, in struct.iter_unpack("<i", data[start+4:pos-4]):
            size, = struct.unpack_from("<I", data, pos+15)
            payload = data[pos+19:pos+19+size]
            pos += 19+size
            if len(payload) != size or tick < 0:
                raise ValueError(f"Invalid event key in {path}")
            yield tick / 800, payload
    if not movie:
        raise ValueError(f"No event timeline in {path}")


def clip_fields(payload):
    """Read the name, boolean, and array properties of one clip."""
    pos, fields = 8, {}

    def text():
        nonlocal pos
        length, = struct.unpack_from("<I", payload, pos)
        value = payload[pos+4:pos+4+length]
        if not value.endswith(b"\0"):
            raise ValueError("Invalid clip text")
        pos += 4+length
        return value[:-1].decode("ascii")

    while (name := text()) != "None":
        kind = text()
        size, _ = struct.unpack_from("<II", payload, pos)
        pos += 8
        if kind == "BoolProperty":
            value = payload[pos] == 1
            pos += 2
        elif kind == "ArrayProperty":
            inner = text()
            end = pos + 1 + size
            count, = struct.unpack_from("<I", payload, pos+1)
            pos += 5
            value = []
            for _ in range(count):
                if inner == "NameProperty":
                    value.append(text())
                elif inner == "BoolProperty":
                    value.append(payload[pos] == 1)
                    pos += 1
                else:
                    raise ValueError(f"Unsupported clip array {inner}")
            if pos != end:
                raise ValueError("Invalid clip array")
        elif kind == "NameProperty":
            pos += 1
            value = text()
        elif kind in ("FloatProperty", "IntProperty") and size == 4:
            value, = struct.unpack_from("<f" if kind == "FloatProperty" else "<i", payload, pos+1)
            pos += 5
        else:
            raise ValueError(f"Unsupported clip property {kind}")
        fields[name.rsplit("_", 2)[0]] = value
    return fields


def music_cues(path):
    """Read Clip_BGM requests from the scene's manual sound sequence."""
    for frame, payload in clip_events(path):
        if b"MusicName_" not in payload:
            continue
        at = payload.index(b"NameProperty\0", payload.index(b"MusicName_")) + 22
        length, = struct.unpack_from("<I", payload, at)
        value = payload[at+4:at+4+length]
        if not value.endswith(b"\0") or frame % 1:
            raise ValueError(f"Invalid music key in {path}")
        yield int(frame), value[:-1].decode("ascii")


def cut_starts(path):
    """Read the first frame of each named camera cut."""
    names = package_names(path)
    movie, sections = b"", []
    for _, kind, _, data in package_exports(path, names, {"MovieScene", "MovieSceneCameraCutSection"}.__contains__):
        if kind == "MovieScene":
            movie = data
        else:
            sections.append(data)
    starts = {}
    for data in sections:
        # The camera binding is the ID that precedes the camera's name.
        at = movie.index(data[9:25]) + 16
        length, = struct.unpack_from("<I", movie, at)
        cut = movie[at+4:at+3+length].decode("ascii").rpartition("_CAM_")[2]
        tick, = struct.unpack_from("<i", data, 57)
        if len(data) != 89 or data[56] != 1 or not cut.startswith("C") or tick < 0 or tick % 800:
            raise ValueError(f"Unsupported camera cut in {path}")
        starts[cut] = min(tick // 800, starts.get(cut, tick // 800))
    return starts


def cut_jumps(root, scenes):
    """List the shots each scene skips by itself, and the story flags that decide it."""
    source, rows = root / "music", []
    for scene in scenes:
        path = source / f"{scene}_CutEvent.uasset"
        if not path.exists():
            continue
        events = [(frame, clip_fields(payload)) for frame, payload in clip_events(path)
                  if b"Goto_" in payload or b"StoryFlag_" in payload and b"OFF_" in payload]
        starts = cut_starts(source / f"{scene}_Camera.uasset") if events else {}
        found = []
        for frame, clip in events:
            if frame % 1:
                raise ValueError(f"Invalid jump key in {path}")
            # Loops back to an earlier shot do not affect a forward seek.
            targets = [None if cut == "None" or starts[cut] <= frame else starts[cut]
                       for cut in ([clip["Goto"], "None"] if "Goto" in clip else (clip["ON"], clip["OFF"]))]
            if targets == [None, None]:
                continue
            flags = []
            if "Goto" not in clip:
                extra = clip.get("AdditionalStoryFlags", [])
                wanted = clip.get("AdditionalStoryFlagConditions", [])
                flags = [(clip["StoryFlag"], clip.get("StoryFlagCondition", True))]
                flags += zip(extra, wanted + [True] * (len(extra) - len(wanted)))
            flags = [f"{name}={int(value)}" for name, value in flags if name != "None"]
            match = "all" if clip.get("ANDCondition", clip.get("AllFlagTrue", True)) else "any"
            found.append((int(frame), targets, match, flags))
        # Of several jumps on one frame, the default without conditions comes last.
        for frame, targets, match, flags in sorted(found, key=lambda jump: (jump[0], -len(jump[3]))):
            rows.append((scene, frame, *("-" if t is None else t for t in targets), match, ",".join(flags) or "-"))
    with (root / "cutscene-jumps.tsv").open("w", encoding="utf8", newline="") as output:
        print("# Scene\tFrame (30 fps)\tTo\tElse to\tMatch\tStory flags", file=output)
        for row in rows:
            print(*row, sep="\t", file=output)
    print(len(rows), "jumps across", len({row[0] for row in rows}), "scenes")


def fade_plan(root):
    """List each scene's fades to and from black or white."""
    catalog = {line.split("\t")[0] for line in
               Path("data/scene-details.tsv").read_text(encoding="utf8").splitlines()[1:]}
    rows = []
    for path in sorted((root / "music").glob("EV_*Event.uasset")):
        scene = path.stem.rpartition("_")[0]
        if scene not in catalog:
            continue
        for frame, payload in clip_events(path):
            if b"\0From_2_" not in payload:
                continue
            clip = clip_fields(payload)
            if frame % 1 or clip["Frame"] < 0 or not {clip["From"], clip["To"]} <= {0, 1}:
                raise ValueError(f"Unsupported fade in {path}")
            rows.append((scene, int(frame), int(clip["From"]), int(clip["To"]), clip["Frame"],
                         "white" if clip["White"] else "black"))
    rows.sort(key=lambda row: row[:2])
    with (root / "cutscene-fades.tsv").open("w", encoding="utf8", newline="") as output:
        print("# Scene\tFrame (30 fps)\tFrom\tTo\tFrames\tColor", file=output)
        for row in rows:
            print(*row, sep="\t", file=output)
    print(len(rows), "fades across", len({row[0] for row in rows}), "scenes")


def music_plan(root):
    """Resolve each cue to the track and section named in Rebirth's music list."""
    source = root / "music"
    tracks = {name.lower(): row for name, row in table(source / "BGMList.uasset")}
    assets = {name.lower(): name for name in (source / "tracks.txt").read_text(encoding="utf8").split()}
    rows = []
    for path in sorted(source.glob("EV_*_ManualSE.uasset")):
        scene, last = path.stem.removesuffix("_ManualSE"), None
        for frame, name in sorted(music_cues(path)):
            row = tracks.get(name.lower(), {})
            if not row and name != "None":
                raise ValueError(f"Unlisted music {name} in {scene}")
            cue = (assets[row["BGMName"].lower()] if row else "-",
                   row.get("SectionName00", "-"), row.get("ModeBGM", "-"))
            # Asking for the track that is already playing does not restart it.
            if cue != last:
                rows.append((scene, frame, name, *cue))
            last = cue
    with (root / "cutscene-music.tsv").open("w", encoding="utf8", newline="") as output:
        print("# Scene\tFrame (30 fps)\tCue\tTrack\tSection\tMode", file=output)
        for row in rows:
            print(*row, sep="\t", file=output)
    print(len(rows), "music cues across", len({row[0] for row in rows}), "scenes")
    cut_jumps(root, sorted({row[0] for row in rows}))


def prop_visibility(path, children):
    """Match each named object binding to its own full-length boolean track."""
    names = package_names(path)
    wanted = {"MovieScene", "EndCinemaVisibilityTrack", "MovieSceneBoolSection"}
    exports = {i: (kind, data) for i, kind, _, data in package_exports(path, names, wanted.__contains__)}
    movie, = (data for kind, data in exports.values() if kind == "MovieScene")
    if movie[-32:-20] != bytes.fromhex("0003c05d000000031e000000"):
        raise ValueError(f"Unsupported time base in {path}")
    out = {}
    for child in children:
        # Possessable and object binding names both appear in MovieScene.
        # Only the binding (header 00 07, GUID, FString) owns track references.
        label = child.encode("ascii") + b"\0"
        at = movie.rfind(struct.pack("<I", len(label)) + label)
        if at < 18 or movie[at-18:at-16] != b"\0\7":
            continue
        at += 4 + len(label)
        count, = struct.unpack_from("<I", movie, at)
        if count > (len(movie)-at-4)//4:
            raise ValueError(f"Invalid binding in {path}")
        tracks = [exports[i][1] for i, in struct.iter_unpack("<I", movie[at+4:at+4+4*count])
                  if i in exports and exports[i][0] == "EndCinemaVisibilityTrack"]
        if len(tracks) != 1 or tracks[0][23:27] != b"\1\0\0\0":
            continue
        section, = struct.unpack_from("<I", tracks[0], 27)
        kind, curve = exports.get(section, ("", b""))
        if kind != "MovieSceneBoolSection" or curve[:10] not in (
                bytes.fromhex("010201020d0300020203"), bytes.fromhex("010201020d0300020105")):
            continue
        size, = struct.unpack_from("<I", curve, 10)
        split = 14 + 4*size
        if not size or curve[split:split+4] != curve[10:14] or curve[-30:-20] != movie[-42:-32]:
            continue
        changes = []
        last = None
        for (tick,), visible in zip(struct.iter_unpack("<i", curve[14:split]),
                                    curve[split+4:split+4+size], strict=True):
            if tick % 800 or visible > 1 or tick < 0:
                raise ValueError(f"Unsupported visibility key for {child}")
            if visible != last:
                changes.append(f"{tick//800}={visible}")
                last = visible
        out[child] = ",".join(changes)
    return out


def attachment_plan(root):
    rows = []
    total = 0
    for line in Path("data/cutscene-levels.tsv").read_text(encoding="utf8").splitlines():
        if not line.startswith("EV_"):
            continue
        scene = line.split("\t")[0]
        cast = dict(read_cast(root / f"IDTable-{scene}_IDTable.uasset"))
        seen = set()
        keys = list(constraint_keys(root / "constraints" / f"{scene}_Constraint.uasset"))
        visibility = prop_visibility(root / "constraints" / f"{scene}_Character.uasset", {key[1] for key in keys})
        for frame, child, parent, socket in keys:
            total += 1
            prop, actor = cast[child][1], cast[parent][1]
            # Character rides and set pieces belong to other systems. Anonymous
            # crowd bindings cannot be resolved reliably by actor name.
            if not cast[child][0].startswith(("FA", "WE")) or not prop or not actor or socket == "Bad Constraint":
                continue
            if (frame, prop) in seen:
                raise ValueError(f"Ambiguous attachment for {prop} at {frame} in {scene}")
            seen.add((frame, prop))
            rows.append((scene, frame, prop, actor, socket, visibility.get(child, "?")))
    with (root / "cutscene-attachments.tsv").open("w", encoding="utf8", newline="") as output:
        print("# Scene\tFrame (30 fps)\tProp\tOwner\tSocket\tVisibility", file=output)
        for row in sorted(rows):
            print(*row, sep="\t", file=output)
    print(total, "constraints,", len(rows), "prop keys across", len({row[0] for row in rows}), "scenes")


# Blueprint names use romanized Japanese. Playable characters come first, in rePoser's order.
CAST = {
    "cloud": "Cloud", "cloudage14": "Cloud", "barret": "Barret", "tifa": "Tifa", "tifaage13": "Tifa",
    "aerith": "Aerith", "aerithage7": "Aerith", "redxiii": "Red XIII", "yuffie": "Yuffie",
    "caitsith": "Cait Sith", "zack": "Zack", "sephiroth": "Sephiroth", "bizarrosephiroth": "Sephiroth",
    "vincent": "Vincent", "vincentvalentine": "Vincent", "cid": "Cid",
    "aniyan": "Andrea Rhodea", "biggs": "Biggs", "billy": "Billy", "bugenhagen": "Bugenhagen",
    "chadley": "Chadley", "shinrajoshu": "Chadley", "chocobosam": "Chocobo Sam", "cissnei": "Cissnei",
    "claudia": "Claudia", "corneo": "Don Corneo", "darknation": "Darkstar", "dio": "Dio", "dyne": "Dyne",
    "eleanor": "Eleanor", "elena": "Elena", "elmina": "Elmyra", "est": "Ester", "ferrycaptain": "Titov",
    "gilgamesh": "Gilgamesh", "ginattak": "Gi Nattak", "heidegger": "Heidegger", "hojo": "Hojo",
    "ifalna": "Ifalna", "jenovabirth": "Jenova", "jenovabirthp2": "Jenova", "jenovalife": "Jenova",
    "jessie": "Jessie", "joe": "Joe", "johnny": "Johnny", "kalminnowner": "Broden",
    "kalminnownerblackmantle": "Broden", "kotchi": "Kotch", "kyrie": "Kyrie", "locche": "Roche",
    "locchehalfnaked": "Roche", "loccheblackmantle": "Roche", "madammom": "Madam M", "marin": "Marlene",
    "midgarzolom": "Midgardsormr", "myrna": "Myrna", "nero": "Nero", "palmer": "Palmer",
    "priscilla": "Priscilla", "reeve": "Reeve", "reno": "Reno", "rude": "Rude", "rufus": "Rufus",
    "scarlet": "Scarlet", "scotch": "Burke", "sonon": "Sonon", "tifapapa": "Brian Lockhart",
    "tseng": "Tseng", "underjunonmayor": "Rhonda", "wedge": "Wedge", "zangan": "Zangan",
}


def cast_names(root):
    """List the named characters each scene binds. Crowds, creatures, and props are left out."""
    order = {name: i for i, name in enumerate(dict.fromkeys(CAST.values()))}
    scenes = {}
    with (root / "cast.tsv").open(encoding="utf8") as source:
        for row in csv.DictReader(source, delimiter="\t"):
            cast = scenes.setdefault(row["Scene"], set())
            code, *parts = row["Blueprint"].split("_")
            if not code.startswith(("pc", "np", "eb", "su", "en")):
                continue
            # An enemy costume can carry the character's name in the variant instead.
            name = CAST.get(parts[1]) or (CAST.get(parts[2]) if parts[1] == "soldier3rd" else None)
            if name:
                cast.add(name)
    with (root / "cutscene-cast.tsv").open("w", encoding="utf8", newline="") as output:
        print("# Scene\tCharacters", file=output)
        for scene, cast in sorted(scenes.items()):
            if cast:
                print(scene, ", ".join(sorted(cast, key=order.get)), sep="\t", file=output)
    count = Counter(name for cast in scenes.values() for name in cast)
    print(sum(map(bool, scenes.values())), "scenes with named characters,", count.most_common())


def audit():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stock-lighting", action="store_true", help="Audit stock light subsequences and sky metadata")
    parser.add_argument("--resolve", action="store_true", help="Generate a candidate dependency index from installed packages")
    parser.add_argument("--lighting", action="store_true", help="Generate a candidate manifest with matching world sky layers")
    parser.add_argument("--attachments", action="store_true", help="Resolve authored prop attachments against the scene cast")
    parser.add_argument("--music", action="store_true", help="Resolve authored music cues, shot jumps, and screen fades")
    parser.add_argument("--cast", action="store_true", help="Name each scene's characters from an existing cast.tsv")
    args = parser.parse_args()
    root = Path("target/cutscene-audit")
    if args.cast:
        cast_names(root)
        return
    if args.attachments:
        attachment_plan(root)
        return
    if args.music:
        music_plan(root)
        fade_plan(root)
        return
    live = live_results(root)
    # Continuous playback checks record the held frame separately from short probes.
    endpoints = root / "endpoints.tsv"
    if endpoints.exists():
        recorded = endpoints.stat().st_mtime
        with endpoints.open(encoding="utf-8-sig") as checks:
            for row in csv.DictReader(checks, delimiter="\t"):
                key = (row["Scene"], "play")
                remaining = float(row["DurationSeconds"]) - float(row["PositionSeconds"])
                if (row["State"] == "paused" and abs(remaining - 1 / 30) < 0.00001
                        and recorded >= live.get(key, (0,))[0]):
                    detail = f'{row["PositionSeconds"]} / {row["DurationSeconds"]} seconds at 30 fps'
                    live[key] = (recorded, "final frame", detail)
    visuals = {}
    if (root / "visual.tsv").exists():
        with (root / "visual.tsv").open(encoding="utf8") as samples:
            visuals = {row["Scene"]: row for row in csv.DictReader(samples, delimiter="\t")}
    skies = {}
    map_paths = {}
    packages = set()
    maps, blueprints, assets = set(), set(), set()
    with (root / "packages.txt").open(encoding="utf8") as index:
        for line in index:
            p = line.strip().lower()
            if "/end/content/" in p:
                packages.add("/game/" + p.split("/end/content/",1)[1].rsplit(".",1)[0])
            if p.endswith(".umap") and "/level/game/field/" in p:
                path = "/Game/" + line.strip()[p.index("/end/content/")+len("/end/content/"):-5]
                map_paths[path.rsplit("/", 1)[1]] = path
                maps.add(p.rsplit("/", 1)[1][:-5])
                if "/0001-world/layout/lighting/" in p:
                    layer = line.strip().rsplit("/", 1)[1][:-5]
                    skies[layer.lower()] = layer
            elif "/blueprint/character/" in p:
                blueprints.add(p.rsplit("/", 1)[1][:-7])
            elif "/cut/game/" in p:
                assets.add(p.split("/cut/game/", 1)[1][:-7])
    specs = {k.lower():v.get("ContentsModel", "").lower()
             for k,v in table(root / "Resident-CharaSpec.uasset")}
    registered = {}
    groups = {}
    scenes = {}
    folders = []
    for line in Path("data/cutscene-levels.tsv").read_text(encoding="utf8").splitlines():
        if line.startswith("#"):
            continue
        if line.startswith("/Game/"):
            folders.append(line)
            continue
        key, *fields = line.split("\t")
        if key.startswith("@"):
            groups[key[1:]] = fields[0]
        else:
            scenes[key] = fields
    catalog = Path("data/scene-details.tsv").read_text(encoding="utf8").splitlines()[1:]
    if set(scenes) != {line.split("\t")[0] for line in catalog}:
        raise ValueError("Catalog and staging manifest differ")
    if not args.lighting and folders != map_folders(scenes, groups, map_paths):
        raise ValueError("Map folders are out of date. Run --lighting to list them again")
    if args.stock_lighting:
        stock_lighting(root, scenes, skies)
        return
    if args.lighting:
        lighting_plan(root, scenes, skies, map_paths, groups)
        return
    dependencies = Path("data/cutscene-dependencies.tsv")
    if args.resolve:
        resolve_dependencies(root, scenes, groups, map_paths, packages)
        dependencies = root / dependencies.name
    for line in dependencies.read_text(encoding="utf8").splitlines():
        if line.startswith("#"):
            continue
        key, mode, additions = line.split("\t")
        if mode in ("interior", "ambient"):
            scenes[key][2:] = ["0", additions]
        elif mode in ("arena", "overlay"):
            scenes[key][3] += "," + additions
    results = []
    cast_report = []
    for key, (bank, location, group, extra) in scenes.items():
        if bank not in registered:
            registered[bank] = dict(table(root / f"{bank}-CutSceneList.uasset"))
        region = "0000-COMON" if bank == "Resident" else bank
        levels = set((groups[group] + "," + extra).split(",")) - {"-"}
        levels -= {p.rsplit("/", 1)[1] for p in levels if p.startswith("/Game/")}
        missing_levels = sorted(name for name in levels
                                if name.lower() not in (packages if name.startswith("/Game/") else maps))
        package = f"{region}/{key}/".lower()
        files = [key, key+"_Character", key+"_Camera", "IDTable/"+key+"_IDTable",
                 "IDTable/Build/"+key+"_IDTable__Pack", "Motion/Build/"+key+"_Body__Pack"]
        missing = [name for name in files if package+name.lower() not in assets]
        if f"/game/level/game/field/{region}/cut/{key}".lower() not in packages:
            missing.append(key+".umap")
        rows = list(read_cast(root / f"IDTable-{key}_IDTable.uasset")) if files[3] not in missing else []
        actors = {v[2] for _,v in rows if v[2]}
        unresolved = sorted(a for a in actors if a.lower() not in blueprints
                            and specs.get(a.lower()) not in blueprints)
        for row_id, fields in rows:
            spec = (fields[2] or "").lower()
            blueprint = spec if spec in blueprints else specs.get(spec, "")
            cast_report.append([key, row_id, *fields[:5], fields[7] or 0,
                                blueprint if blueprint in blueprints else ""])
        references = set()
        parts = [key+".umap", key+".uasset"]
        parts.extend(name+".umap" for name in maps if name.startswith(key.lower()+"_")
                     and name[len(key)+1:].isdigit())
        for file in parts:
            path = root / file
            if path.exists():
                for name in package_names(path):
                    if name.startswith("/Game/"):
                        ref = name.split(".",1)[0].lower()
                        # FName stores non-zero-padded numeric suffixes separately.
                        if ref.endswith("/"+key.rsplit("_",1)[0].lower()):
                            ref = ref.rsplit("/",1)[0] + "/" + key.lower()
                        references.add(ref)
        absent = sorted(references-packages)
        flags = []
        if absent:
            flags.append("references")
        if key not in registered[bank]:
            flags.append("unlisted")
        if not levels:
            flags.append("no layers")
        if missing_levels:
            flags.append("environment")
        if missing:
            flags.append("packages")
        if unresolved:
            flags.append("cast")
        probe = live.get((key, "probe"), (0, "untested", ""))
        play = live.get((key, "play"), (0, "untested", ""))
        sample = visuals.get(key, {})
        results.append([key, ",".join(flags) or "indexed", location, len(levels), len(rows),
                        len(actors), ",".join(unresolved), ",".join(missing), ",".join(missing_levels),
                        len(references), ",".join(absent), sample.get("Target",""), sample.get("Visual",""),
                        sample.get("Notes",""), probe[1], probe[2], play[1], play[2]])
    with (root / "cast.tsv").open("w", encoding="utf8", newline="") as cast:
        writer = csv.writer(cast, delimiter="\t", lineterminator="\n")
        writer.writerow(["Scene","Row","Binding","Actor","Specification","Location",
                         "FieldAccessor","Mode","Blueprint"])
        writer.writerows(cast_report)
    with (root / "report.tsv").open("w", encoding="utf8", newline="") as report:
        writer = csv.writer(report, delimiter="\t", lineterminator="\n")
        writer.writerow(["Scene","Review","Location","Layers","CastRows","Specs","UnresolvedSpecs",
                         "MissingPackages","MissingLayers","References","UnresolvedReferences",
                         "Target","Visual","Notes","Probe","ProbeDetail","Playback","PlaybackDetail"])
        writer.writerows(results)
    print(len(results), "scenes,", sum(r[4] for r in results), "cast rows,", Counter(r[1] for r in results))
    print("Load probes", Counter(r[-4] for r in results), "Playback", Counter(r[-2] for r in results))

if __name__ == "__main__":
    audit()

