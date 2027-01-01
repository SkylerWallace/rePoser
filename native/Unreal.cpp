#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include "Unreal.h"
#include "rebirth_addr.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <limits>
#include <stdexcept>
#include <unordered_map>

namespace reposer::unreal {
namespace {

// UE4.26 reflection metadata layout. Functions and globals are resolved in
// the loaded executable, and each reflected argument carries its own offset.
constexpr std::size_t objectFlags = 0x08, objectType = 0x10, objectName = 0x18, objectOuter = 0x20;
constexpr std::size_t superStruct = 0x40, children = 0x48, childProperties = 0x50, structSize = 0x58;
constexpr std::size_t fieldClass = 0x08, fieldNext = 0x20, fieldName = 0x28;
constexpr std::size_t arrayDim = 0x38, elementSize = 0x3C, propertyFlags = 0x40, propertyOffset = 0x4C;
constexpr std::size_t propertyDetail = 0x78, functionParameterSize = 0xB6, nativeEntry = 0xD8;
constexpr std::uint32_t classDefaultObject = 0x10;

using Dispatch = void(*)(Address, Address, void*);
using FindObject = Address(*)(Address, Address, const wchar_t*, bool);
using ConstructName = void(*)(Name*, const wchar_t*, int);
using Free = void(*)(void*);
Dispatch dispatch;
FindObject findObject;
ConstructName constructName;
Free freeMemory;
const std::uint32_t* threadId;
const std::uint32_t* collecting;
const std::uint8_t* savingPackage;

template<class T>
T binding(const char* name, rebirth_addr::Result result) {
    if (!result) throw std::runtime_error(std::string("Could not resolve ") + name + ": " + result.detail);
    return reinterpret_cast<T>(result.address);
}

bool equal(Name left, Name right) {
    return left.index == right.index && left.number == right.number;
}

Name existingName(std::string_view expected) {
    static std::unordered_map<std::string, Name> names;
    const std::string key(expected);
    const auto found = names.find(key);
    if (found != names.end()) return found->second;
    Name value{};
    constructName(&value, widen(expected).c_str(), 0);
    if (value.index) names.emplace(key, value);
    return value;
}

class Call {
public:
    Call(Address object, const char* method) : object_(object), function_(findFunction(object, method)) {
        if (!function_) throw std::runtime_error(std::string("Missing Unreal function ") + method);
        if (parameterSize(function_) > parameters_.size()) throw std::runtime_error("Oversized Unreal function");
    }

    template<class T>
    Call& put(const char* key, const T& value) {
        write(parameter<T>(key), value);
        return *this;
    }

    template<class T>
    T get(const char* key = "ReturnValue") const { return read<T>(parameter<T>(key)); }

    void run() { invoke(object_, function_, parameters_.data()); }

    template<class T>
    Address parameter(const char* key) const {
        auto field = findProperty(function_, key);
        if (!field || field.dimension() != 1 || field.size() != sizeof(T) || field.offset() < 0 ||
            field.offset() + sizeof(T) > static_cast<std::size_t>(parameterSize(function_))) {
            throw std::runtime_error(std::string("Unexpected Unreal parameter layout for ") + key);
        }
        return const_cast<Address>(parameters_.data()) + field.offset();
    }

private:
    Address object_;
    Address function_;
    alignas(16) std::array<std::byte, 512> parameters_{};
};

struct alignas(16) Transform {
    float quaternion[4];
    float location[4];
    float scale[4]{1, 1, 1, 0};
};

// Use the reflected socket API after physics. The engine's bulk pose-copy
// helper can encounter an unavailable source buffer during animation evaluation.
class BonePoseReader {
public:
    explicit BonePoseReader(Address mesh)
        : call_(mesh, "GetSocketTransform"), name_(call_.parameter<Name>("InSocketName")),
          result_(call_.parameter<Transform>("ReturnValue")) {
        call_.put("TransformSpace", std::uint8_t{2}); // RTS_Component
    }

    Transform readPose(Name bone) {
        write(name_, bone);
        call_.run();
        return read<Transform>(result_);
    }

private:
    Call call_;
    Address name_;
    Address result_;
};

class BonePoseWriter {
public:
    explicit BonePoseWriter(Address mesh)
        : call_(mesh, "SetBoneTransformByName"), name_(call_.parameter<Name>("BoneName")),
          pose_(call_.parameter<Transform>("InTransform")) {
        call_.put("BoneSpace", std::uint8_t{1}); // EBoneSpaces::ComponentSpace
    }

    void writePose(Name bone, const Transform& pose) {
        write(name_, bone);
        write(pose_, pose);
        call_.run();
    }

private:
    Call call_;
    Address name_;
    Address pose_;
};

// Use double for the blend arithmetic, as in the Studio script, before
// converting back to the engine's single-precision transform.
struct Quaternion { double x, y, z, w; };

Quaternion rotation(const Transform& pose) {
    const auto& q = pose.quaternion;
    return {q[0], q[1], q[2], q[3]};
}

Quaternion conjugate(Quaternion q) { return {-q.x, -q.y, -q.z, q.w}; }

Quaternion multiply(Quaternion a, Quaternion b) {
    return {a.w*b.x + a.x*b.w + a.y*b.z - a.z*b.y,
            a.w*b.y - a.x*b.z + a.y*b.w + a.z*b.x,
            a.w*b.z + a.x*b.y - a.y*b.x + a.z*b.w,
            a.w*b.w - a.x*b.x - a.y*b.y - a.z*b.z};
}

Transform transform(const float (&location)[3], const float (&rotation)[3]) {
    constexpr auto halfRadians = 3.14159265358979323846f / 360;
    const float pitch = rotation[0] * halfRadians, yaw = rotation[1] * halfRadians, roll = rotation[2] * halfRadians;
    const auto sp = std::sin(pitch), cp = std::cos(pitch), sy = std::sin(yaw), cy = std::cos(yaw);
    const auto sr = std::sin(roll), cr = std::cos(roll);
    return {{cr * sp * sy - sr * cp * cy, -cr * sp * cy - sr * cp * sy,
             cr * cp * sy - sr * sp * cy, cr * cp * cy + sr * sp * sy},
            {location[0], location[1], location[2], 0}};
}

Address classByName(const char* key) { return reinterpret_cast<Address>(rebirth_addr::live_find_class(key)); }

}

void resolve() {
    dispatch = binding<Dispatch>("ProcessEvent", rebirth_addr::resolve("ue.UObject.ProcessEvent", true));
    findObject = binding<FindObject>("StaticFindObject", rebirth_addr::resolve("ue.StaticFindObject"));
    constructName = binding<ConstructName>("FName", rebirth_addr::resolve("ue.FName.FName_TCHAR"));
    // The FString destructor calls the engine allocator's free wrapper.
    freeMemory = binding<Free>("FMemory::Free", rebirth_addr::scan(
        "B8 28 00 00 00 E8 ?? ?? ?? ?? 48 2B E0 48 8B 09 48 85 C9 75 ?? 48 83 C4 28 C3 "
        "48 83 C4 28 E9 ?? ?? ?? ?? CC B8 28 00 00 00", 0, 31));
    threadId = binding<const std::uint32_t*>("GGameThreadId", rebirth_addr::scan(
        "FF 15 ?? ?? ?? ?? 49 8B CC 44 88 2D ?? ?? ?? ?? 89 05 ?? ?? ?? ?? E8 ?? ?? ?? ?? 49 8B C4 48 FF C0", 0, 18));
    collecting = binding<const std::uint32_t*>("GIsGarbageCollecting", rebirth_addr::scan(
        "33 C0 F0 44 0F B1 3D ?? ?? ?? ?? 74 39 4C 8D 05 ?? ?? ?? ?? BA 66 01 00 00", 0, 7));
    savingPackage = binding<const std::uint8_t*>("GIsSavingPackage", rebirth_addr::scan(
        "45 33 FF 45 8A E9 44 38 3D ?? ?? ?? ?? 49 8B D8 48 8B FA 4C 8B F1", 0, 9));
    for (const auto address : {static_cast<const void*>(threadId), static_cast<const void*>(collecting),
                               static_cast<const void*>(savingPackage)}) {
        MEMORY_BASIC_INFORMATION region{};
        if (!VirtualQuery(address, &region, sizeof(region)) || region.AllocationBase != GetModuleHandleW(nullptr) ||
            region.State != MEM_COMMIT || region.Protect != PAGE_READWRITE) {
            throw std::runtime_error("Rebirth runtime state did not resolve to writable game data");
        }
    }
}

std::uint32_t gameThread() { return threadId ? *threadId : 0; }
bool canInvoke() { return GetCurrentThreadId() == gameThread() && !*collecting && !*savingPackage; }

// The three orphan maps still ship with their own asset actors and packs.
// Extend only the current bank's lookup view, keeping its cooked data intact.
int supplementScene(Address table, Name scene, Name bank, Name location, bool remove, Address base) {
    struct Entry { Name id; int index, next, bucket; };
    struct Index {
        Array entries;
        std::byte allocation[20];
        int freeCount;
        int* buckets;
        int size;
    };
    static_assert(sizeof(Entry) == 20 && offsetof(Index, buckets) == 40);
    struct View {
        Address owner{}, originalIndex{}, originalRows{};
        Name key{};
        Index index{};
        Array rows{};
        std::vector<Entry> entries;
        std::vector<std::byte> storage;
        int head{};
    };
    static View view;
    const auto id = name(scene);
    if (!remove && (!location.index || fullName(table).find("/Field/" + name(bank) +
        "/CutSceneList.CutSceneList") == std::string::npos)) return -1;
    const auto source = read<Address>(table, 0x58);
    if (!source) return -2;
    const auto data = source + 0x58;
    const auto index = read<Address>(data, 8);
    const auto rows = read<Address>(data, 16);
    if (remove) {
        if (view.owner != data || !equal(view.key,scene) ||
            index != reinterpret_cast<Address>(&view.index) || rows != reinterpret_cast<Address>(&view.rows)) return -3;
        write(data+8,view.originalIndex);
        write(data+16,view.originalRows);
        view.owner = nullptr;
        return 1;
    }
    if (view.owner || !index || !rows) return -4;
    auto resolve = [](Address slot) {
        const auto value = read<std::intptr_t>(slot);
        return value & 1 ? slot + (value >> 1) : reinterpret_cast<Address>(value);
    };
    const int count = read<int>(index,8);
    if (count < 2 || count > 512 || read<int>(index,36) || read<int>(rows,8) != count) return -5;
    const auto first = resolve(rows);
    const auto pairs = resolve(index);
    if (!first || !pairs) return -6;
    auto lookup = [base](Name key) {
        alignas(16) std::array<std::byte,32> result{};
        reinterpret_cast<void(*)(void*,Name)>(base + 0xfac814)(result.data(),key);
        return read<Address>(result.data(),8);
    };
    constexpr int stride = 584;
    view.entries.resize(count+1);
    std::memcpy(view.entries.data(), pairs, count*sizeof(Entry));
    for (int i=0; i<count; ++i) {
        auto& entry = view.entries[i];
        if (entry.index < 0 || entry.index >= count || !entry.id.index) return -7;
        if (entry.index == 1 && lookup(entry.id) != first+stride)
            throw std::runtime_error("Unsupported cutscene row stride " +
                std::to_string(reinterpret_cast<intptr_t>(lookup(entry.id))-reinterpret_cast<intptr_t>(first)));
        entry.next = i-1;
        entry.bucket = 0;
    }
    view.entries[count] = {scene,count,count-1,0};
    view.head = count;
    view.index.entries = {view.entries.data(),count+1,count+1};
    view.index.buckets = &view.head;
    view.index.size = 1;
    view.storage.assign((count+1)*stride,std::byte{});
    const auto copy = view.storage.data();
    std::memcpy(copy,first,count*stride);
    // Frozen arrays and strings encode pointers relative to each field.
    for (int i=0; i<count; ++i) {
        for (int j=0; j<368; j+=16) {
            const int offset = i*stride+j;
            if (read<intptr_t>(first,offset)&1) write(copy+offset,resolve(first+offset));
        }
    }
    const auto row = copy+count*stride;
    write(row+368,location);
    const char* suffixes[] = {"_Asset","_Sound__Pack","_Voice__Pack","_Effect__Pack","_Body__Pack",
        "_Facial__Pack","_Extra__Pack","_IDTable__Pack","_Movie__Pack"};
    for (int j=0;j<9;++j) write(row+416+8*j,makeName(widen(id+suffixes[j])));
    write(row+488,bank);
    write(row+500,15000.f);
    view.rows = {copy,count+1,count+1};
    view.key = scene;
    view.owner = data;
    view.originalRows = rows;
    view.originalIndex = index;
    write(data+16,&view.rows);
    write(data+8,&view.index);
    if (lookup(scene) == row) return 1;
    write(data+8,index);
    write(data+16,rows);
    view.owner = nullptr;
    return -8;
}

int cinematic(Name scene, std::string_view action, Address table, Name region, int ticket, Name& original, Name location) {
    const auto base = reinterpret_cast<Address>(GetModuleHandleW(nullptr));
    const auto header = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + read<DWORD>(base, 60));
    if (header->FileHeader.TimeDateStamp != 0x6a16ced2 || header->OptionalHeader.SizeOfImage != 0x99d9000 ||
        std::memcmp(base + 0xb98668, "\x48\x89\x4c\x24\x08\xb8\x28\x00\x00\x00\xe8\x09\x35\x5d\x01", 15) ||
        std::memcmp(base + 0x12b7d60, "\x48\x89\x4c\x24\x08\x53\xb8\x20\x00\x00\x00\xe8\x10\x3e\xeb\x00", 16))
        throw std::runtime_error("This build of Rebirth does not support cinematic playback.");
    if (!canInvoke() || !scene.index || !read<Address>(base, 0x8f32308))
        throw std::runtime_error("The cinematic manager is unavailable.");
    if (action == "hideMarkers" || action == "showMarkers") {
        // EndFieldOnOffTable uses reference counts. Balance only the holds
        // acquired here so field scripts retain their own visibility rules.
        const auto field = read<Address>(base, 0x8f325b8);
        if (!field || !read<Address>(field, 0x170)) return 0;
        using SetFieldFlag = void(*)(unsigned char, Name, bool);
        const bool hide = action == "hideMarkers";
        const auto change = reinterpret_cast<SetFieldFlag>(base + (hide ? 0x10d10ec : 0x10d10bc));
        for (const auto flag : {15, 34, 84}) { // OverheadMenu, TargetIcons, QuestIcon
            if (hide || read<int>(read<Address>(field, 0x170), 0x1a1238c + flag * 4) > 0)
                change(static_cast<unsigned char>(flag), Name{}, false);
        }
        return 1;
    }
    if (action == "resetCamera") {
        // The Reset Camera button points the field camera the way the player
        // faces. Rebirth rebuilds the orbit from these angles on its next tick.
        // Other camera modes use a different class here and are left alone.
        constexpr int fieldCamera = 0x2cb0, pitch = 0x50, yaw = 0x54;
        if (!table || shortName(type(table)) != "EndPlayerCameraManager") return 0;
        const auto camera = read<Address>(table, fieldCamera);
        if (!camera || read<Address>(camera) != base + 0x65437a8) return 0;
        write(camera + pitch, -10.f);
        write(camera + yaw, static_cast<float>(ticket) / 100.f);
        return 1;
    }
    using Stream = int(*)(unsigned char, Name, bool);
    if (action == "pending")
        return ticket >= 0 && reinterpret_cast<bool(*)(int)>(base + 0x1968864)(ticket);
    if (action == "stream" || action == "unstream")
        return action == "stream" ? reinterpret_cast<Stream>(base + 0xdc72b4)(200, scene, false)
                                  : reinterpret_cast<Stream>(base + 0xdc726c)(255, scene, false);
    if (action == "stageBattle" || action == "restoreBattle") {
        // The cinematic manager reads CutSceneListLevel when handing control
        // back to gameplay. A remote encounter has no territory in this world.
        constexpr int territory = 160, battleStart = 176;
        // Only restore the row we detached, even if a world change replaced the bank.
        static struct { Address record; Name scene, target; } detached{};
        if (std::memcmp(base + 0xed0056, "\xe8\x9d\xb6\xd2\xff", 5) ||
            std::memcmp(base + 0xed0065, "\x48\x8b\x80\xa0\x00\x00\x00", 7)) return -1;
        alignas(16) std::array<std::byte,32> row{};
        reinterpret_cast<void(*)(void*,Name)>(base + 0xbfb6f8)(row.data(), scene);
        const auto record = read<Address>(row.data(),8);
        if (!record) return action == "stageBattle" ? 0 : -2;
        const auto target = read<Name>(record,territory);
        const auto start = read<int>(record,battleStart);
        if (action == "stageBattle" && !start && !target.index) return 0;
        MEMORY_BASIC_INFORMATION page{};
        if (!VirtualQuery(record+territory,&page,sizeof(page)) || page.Protect != PAGE_READWRITE ||
            record+battleStart+4 > static_cast<Address>(page.BaseAddress)+page.RegionSize) return -3;
        if (action == "restoreBattle") {
            if (record != detached.record || !equal(scene, detached.scene) ||
                !equal(region, detached.target) || start || target.index || ticket != 1) return -4;
            write(record+territory,region);
            write<int>(record+battleStart,1);
            detached = {};
            return 1;
        }
        if (start != 1) return -5;
        detached = {record, scene, target};
        original = target;
        write<int>(record+battleStart,0);
        write(record+territory,Name{});
        return 1;
    }
    if (action == "listed" || action == "stageCamera" || action == "restoreCamera") {
        alignas(16) std::array<std::byte,32> row{};
        reinterpret_cast<void(*)(void*,Name)>(base + 0xfac814)(row.data(), scene);
        const auto record = read<Address>(row.data(),8);
        if (action == "listed") return record != nullptr;
        // CutSceneList's camera transition modes refer to a field or battle
        // camera which is not present during standalone playback.
        if (!record || !equal(read<Name>(record,488), region) ||
            !equal(read<Name>(record,416), makeName(widen(name(scene)+"_Asset")))) return 0;
        constexpr int start = 572, end = 573;
        MEMORY_BASIC_INFORMATION page{};
        if (!VirtualQuery(record+start,&page,sizeof(page)) || page.Protect != PAGE_READWRITE ||
            record+end >= static_cast<Address>(page.BaseAddress)+page.RegionSize) return 0;
        if (action == "restoreCamera") {
            if ((ticket & 1) && !read<unsigned char>(record,start)) write<unsigned char>(record+start,3);
            if ((ticket & 6) && read<unsigned char>(record,end) == 1)
                write<unsigned char>(record+end,(ticket & 2) ? 2 : 0);
            return 1;
        }
        int mask = 0;
        if (read<unsigned char>(record,start) == 3) mask |= 1;
        if (read<unsigned char>(record,end) == 2) mask |= 2;
        // A chained shot or a battle handoff can leave MainCameraActor at its
        // final coordinates. Ask for the normal field blend on release instead.
        if (read<unsigned char>(record,end) == 0) mask |= 4;
        if (mask & 1) write<unsigned char>(record+start,0);
        if (mask & 6) write<unsigned char>(record+end,1);
        return mask;
    }
    if (table && (action == "cast" || action == "castSpec" || action == "spawnCast" || action == "restoreCast")) {
        if (shortName(type(table)) != "DataTable" || shortName(table) != name(scene) + "_IDTable") return -1;
        const auto rowStruct = findProperty(type(table), "RowStruct");
        if (!rowStruct || rowStruct.size() != sizeof(Address)) return -2;
        const auto rowType = read<Address>(table, rowStruct.offset());
        if (!valid(rowType) || shortName(rowType) != "EndDataTableCutCharaID") return -3;
        const auto actor = findProperty(rowType, "PachiCharaName");
        const auto flags = findProperty(rowType, "PachiCharaFlag");
        const auto spec = findProperty(rowType, "PachiCharaSpec");
        if (!actor || !flags || !spec || actor.size() != 8 || flags.size() != 4 || spec.size() != 8) return -4;
        // The cooked UE4.26 row map directly follows RowStruct. Only accept dense maps.
        const auto map = table + rowStruct.offset() + sizeof(Address);
        const auto rows = read<Array>(map);
        if (!rows.count && ticket < 0) return 0;
        if (!rows.data || rows.count < 1 || rows.count > 4096 || rows.capacity < rows.count ||
            read<int>(map, 40) != rows.count || read<int>(map, 52) != 0) return -5;
        if (ticket < 0) return rows.count;
        if (ticket >= rows.count) return -6;
        const auto pair = static_cast<Address>(rows.data) + 24 * ticket;
        const auto id = name(read<Name>(pair));
        const auto prefix = name(scene) + "_";
        if (id.compare(0, prefix.size(), prefix) != 0) return -7;
        const auto row = read<Address>(pair, 8);
        if (!row || !read<Name>(row, spec.offset()).index) return 0;
        if (action == "castSpec") {
            original = read<Name>(row, spec.offset());
            return 1;
        }
        const auto current = read<Name>(row, actor.offset());
        const int mode = read<int>(row, flags.offset());
        if (action == "cast") {
            // Only named field actors need resolution. Props with a BGFA
            // accessor are provided by the environment levels.
            if (mode || !current.index) return 0;
            original = current;
            return 1;
        }
        // Spawned costumes need a private name or Rebirth resolves the
        // existing field actor again. Restore only our own row changes.
        const int expected = action == "spawnCast" ? 0 : 1;
        const auto alias = location.index ? location : region;
        if (!region.index || !equal(current, expected ? alias : region) || mode != expected) return -8;
        if (location.index) write(row + actor.offset(), expected ? region : alias);
        write<int>(row + flags.offset(), 1 - expected);
        return 1;
    }
    if (table) {
        const auto cls = shortName(type(table));
        const int slot = cls == "EndDataObjectCutSceneList" ? 0x5730b48 :
            cls == "EndDataObjectCutSceneListLevel" ? 0x5732ee0 :
            cls == "EndDataObjectCutSceneBindActorList" ? 0x676ac50 :
            cls == "EndDataObjectCutsceneAssetDataSize" ? 0x5732b48 : 0;
        // Verify the exact data object before invoking its register/unregister pair.
        // Layer 2 compares the object itself when removing a registration.
        if (!slot || !region.index || read<Address>(table) != base + slot - 0x288) return -1;
        if (slot == 0x5730b48 && (action == "supplement" || action == "unsupplement"))
            return supplementScene(table,scene,region,location,action == "unsupplement",base);
        if (action == "register") {
            const auto registry = base + (slot == 0x5730b48 ? 0x87126c0 :
                slot == 0x5732ee0 ? 0x8712710 : slot == 0x676ac50 ? 0x90613c0 : 0x8712670);
            for (int i = 0; i < 3; ++i) {
                const auto entries = read<Array>(registry, i * sizeof(Array));
                if (entries.count < 0 || entries.count > entries.capacity || entries.count > 4096) return -1;
                for (int j = 0; j < entries.count; ++j) {
                    const auto weak = static_cast<Address>(entries.data) + j * 16;
                    if (objectAt(read<int>(weak), read<int>(weak, 4)) == table) return 0;
                }
            }
        }
        if (action != "register" && action != "unregister") return -1;
        const auto fn = read<Address>(base + slot, action == "register" ? 0 : 8);
        reinterpret_cast<void(*)(Address, unsigned char, Name)>(fn)(table, 2, region);
        return 1;
    }
    using Notify = void(*)(Name, int);
    if (action == "load") {
        const int ticket = reinterpret_cast<Stream>(base + 0xdc72b4)(200, scene, false);
        if (ticket < 0) return ticket;
        reinterpret_cast<Notify>(base + 0x18f5888)(scene, ticket);
        return ticket;
    }
    if (action == "release") {
        const int ticket = reinterpret_cast<Stream>(base + 0xdc726c)(255, scene, false);
        if (ticket < 0) return ticket;
        reinterpret_cast<void(*)(Name)>(base + 0x113d3d0)(scene);
        reinterpret_cast<Notify>(base + 0x18f5720)(scene, ticket);
        return ticket;
    }
    if (action == "loaded") return reinterpret_cast<Address(*)(Name)>(base + 0xdc7944)(scene) != nullptr;
    if (action == "ended") return reinterpret_cast<bool(*)(Name)>(base + 0xece5e0)(scene);
    if (action == "actor") {
        auto actor = reinterpret_cast<Address(*)(Address,Name)>(base + 0xecf014)(read<Address>(base,0x8f32308),scene);
        return valid(actor) ? 1 : 0;
    }
    const auto ready = reinterpret_cast<bool(*)(Name)>(base + 0xb98668);
    if (action == "ready") return ready(scene);
    if (action != "play" || !ready(scene)) return false;
    // Match the zero-initialized field playback settings used by the game.
    alignas(16) std::array<std::byte, 32> settings{};
    return reinterpret_cast<bool(*)(Name, const void*)>(base + 0x12b7d60)(scene, settings.data());
}

bool valid(Address object) { return rebirth_addr::live_object_valid(reinterpret_cast<std::uintptr_t>(object)); }

std::string name(Name value) {
    char text[1024];
    if (!rebirth_addr::live_name(value.index, value.number, text, sizeof(text))) return {};
    return text;
}

std::string shortName(Address object) { return object ? name(read<Name>(object, objectName)) : std::string{}; }

std::string fullName(Address object) {
    if (!object) return {};
    std::vector<std::string> path;
    for (auto each = object; each && path.size() < 32; each = outer(each)) path.push_back(shortName(each));
    auto result = shortName(type(object)) + " " + path.back();
    for (auto i = path.size() - 1; i != 0; --i) {
        result += i == path.size() - 2 ? ':' : '.';
        result += path[i - 1];
    }
    return result;
}

std::string narrow(std::wstring_view value) {
    if (value.empty()) return {};
    const auto length = static_cast<int>(value.size());
    const auto bytes = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value.data(), length, nullptr, 0, nullptr, nullptr);
    if (!bytes) throw std::runtime_error("Could not convert a Rebirth string to UTF-8");
    std::string result(bytes, '\0');
    WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, value.data(), length, result.data(), bytes, nullptr, nullptr);
    return result;
}

std::wstring widen(std::string_view value) {
    if (value.empty()) return {};
    const auto length = static_cast<int>(value.size());
    const auto count = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, value.data(), length, nullptr, 0);
    if (!count) throw std::runtime_error("Invalid UTF-8 passed to Rebirth");
    std::wstring result(count, L'\0');
    MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, value.data(), length, result.data(), count);
    return result;
}

Address type(Address object) { return read<Address>(object, objectType); }
Address super(Address structure) { return read<Address>(structure, superStruct); }
Address outer(Address object) { return read<Address>(object, objectOuter); }

bool childOf(Address structure, Address parent) {
    for (int depth = 0; structure && depth < 64; structure = super(structure), ++depth) {
        if (structure == parent) return true;
    }
    return false;
}

bool isA(Address object, Address cls) { return object && cls && childOf(type(object), cls); }
bool isClass(Address object) { return isA(object, classByName("Class")); }

Address find(const std::string& path) {
    return findObject(nullptr, nullptr, widen(path).c_str(), false);
}

Address defaultObject(Address cls) {
    if (!cls) return nullptr;
    auto cursor = std::int32_t{};
    const auto typeName = shortName(cls);
    const auto cdoName = "Default__" + typeName;
    while (auto object = reinterpret_cast<Address>(rebirth_addr::live_find_instance(typeName.c_str(), cdoName.c_str(), cursor))) {
        if (type(object) == cls && (read<std::uint32_t>(object, objectFlags) & classDefaultObject)) return object;
    }
    return nullptr;
}

std::vector<Address> objects(Address cls, bool exact) {
    struct Visit {
        Address cls;
        bool exact;
        std::vector<Address> result;
        std::unordered_map<Address, bool> matches;
    } state{cls, exact};
    if (!cls) return {};
    rebirth_addr::live_visit_objects([](std::uintptr_t value, void* data) {
        auto& state = *static_cast<Visit*>(data);
        auto object = reinterpret_cast<Address>(value);
        if (read<std::uint32_t>(object, objectFlags) & classDefaultObject) return;
        const auto cls = type(object);
        auto [decision, inserted] = state.matches.try_emplace(cls, false);
        if (inserted) decision->second = state.exact ? cls == state.cls : childOf(cls, state.cls);
        if (decision->second) state.result.push_back(object);
    }, &state);
    return std::move(state.result);
}

Address objectAt(std::int32_t index, std::int32_t serial) {
    return reinterpret_cast<Address>(rebirth_addr::live_object_by_index(index, serial));
}

Address findFunction(Address object, std::string_view expected) {
    const auto lookup = existingName(expected);
    if (!lookup.index) return nullptr;
    const auto function = classByName("Function");
    for (auto structure = type(object); structure; structure = super(structure)) {
        auto child = read<Address>(structure, children);
        for (int index = 0; child && index < 65'536; ++index, child = read<Address>(child, 0x28)) {
            if (equal(read<Name>(child, objectName), lookup) && childOf(type(child), function)) return child;
        }
    }
    return nullptr;
}

Address Property::next() const { return read<Address>(field, fieldNext); }
Address Property::type() const { return read<Address>(field, fieldClass); }
Name Property::name() const { return read<Name>(field, fieldName); }
std::string Property::kind() const { return unreal::name(read<Name>(type())); }
int Property::dimension() const { return read<int>(field, arrayDim); }
int Property::size() const { return read<int>(field, elementSize); }
int Property::offset() const { return read<int>(field, propertyOffset); }
std::uint64_t Property::flags() const { return read<std::uint64_t>(field, propertyFlags); }
Address Property::detail() const { return read<Address>(field, propertyDetail); }
Address Property::secondDetail() const { return read<Address>(field, propertyDetail + sizeof(Address)); }

bool Property::boolean(const std::byte* value) const {
    const auto byteIndex = read<std::uint8_t>(field, propertyDetail + 1);
    const auto fieldMask = read<std::uint8_t>(field, propertyDetail + 3);
    return (read<std::uint8_t>(value, byteIndex) & fieldMask) != 0;
}

void Property::setBoolean(Address value, bool enabled) const {
    const auto byteIndex = read<std::uint8_t>(field, propertyDetail + 1);
    const auto byteMask = read<std::uint8_t>(field, propertyDetail + 2);
    const auto fieldMask = read<std::uint8_t>(field, propertyDetail + 3);
    const auto current = read<std::uint8_t>(value, byteIndex);
    write(value + byteIndex, static_cast<std::uint8_t>((current & ~fieldMask) | (enabled ? byteMask : 0)));
}

Property firstProperty(Address structure) { return {read<Address>(structure, childProperties)}; }

Property findProperty(Address structure, std::string_view expected) {
    const auto lookup = existingName(expected);
    if (!lookup.index) return {};
    for (int depth = 0; structure && depth < 64; structure = super(structure), ++depth) {
        int index = 0;
        for (auto member = firstProperty(structure); member && index < 65'536; member = {member.next()}, ++index) {
            if (equal(member.name(), lookup)) return member;
        }
    }
    return {};
}

int structureSize(Address structure) { return read<int>(structure, structSize); }
int parameterSize(Address function) { return read<std::uint16_t>(function, functionParameterSize); }

Address objectWorld(Address object) {
    const auto worldClass = classByName("World");
    const auto levelClass = classByName("Level");
    for (int depth = 0; object && depth < 32; object = outer(object), ++depth) {
        if (isA(object, worldClass)) return object;
        if (isA(object, levelClass)) {
            const auto world = findProperty(type(object), "OwningWorld");
            if (world && world.size() == sizeof(Address)) {
                const auto owner = read<Address>(object, world.offset());
                if (valid(owner) && isA(owner, worldClass)) return owner;
            }
        }
    }
    return nullptr;
}

Address playerController() {
    const auto gameplay = defaultObject(classByName("GameplayStatics"));
    if (!gameplay) return nullptr;
    Address result{};
    std::int32_t cursor{};
    while (auto world = reinterpret_cast<Address>(rebirth_addr::live_find_instance("World", nullptr, cursor))) {
        const auto instance = findProperty(type(world), "OwningGameInstance");
        if (!instance || !read<Address>(world, instance.offset())) continue;
        Call player(gameplay, "GetPlayerController");
        player.put("WorldContextObject", world).put("PlayerIndex", 0).run();
        auto controller = player.get<Address>();
        if (!controller) continue;
        result = controller;
        const auto pawn = findProperty(type(controller), "Pawn");
        if (pawn && read<Address>(controller, pawn.offset())) return controller;
    }
    return result;
}

Address spawn(Address world, Address cls, const float (&location)[3], const float (&rotation)[3]) {
    const auto gameplay = defaultObject(classByName("GameplayStatics"));
    if (!gameplay || !world || !cls) throw std::runtime_error("Could not find the world or actor class");
    const auto where = transform(location, rotation);
    Call begin(gameplay, "BeginDeferredActorSpawnFromClass");
    begin.put("WorldContextObject", world).put("ActorClass", cls).put("SpawnTransform", where)
        .put("CollisionHandlingOverride", std::uint8_t{1}).run();
    auto actor = begin.get<Address>();
    if (!actor) return nullptr;
    Call finish(gameplay, "FinishSpawningActor");
    finish.put("Actor", actor).put("SpawnTransform", where).run();
    return finish.get<Address>();
}

Name makeName(std::wstring_view value) {
    const std::wstring terminated(value);
    Name result{};
    constructName(&result, terminated.c_str(), 1);
    return result;
}

void combinePose(Address body, Address face, Address output, Name parent, const std::vector<PoseBone>& bones) {
    BonePoseReader bodyReader(body);
    BonePoseReader faceReader(face);
    BonePoseWriter writer(output);
    const auto bodyHead = bodyReader.readPose(parent);
    const auto faceHead = faceReader.readPose(parent);
    const auto delta = multiply(rotation(bodyHead), conjugate(rotation(faceHead)));
    const auto undo = conjugate(delta);
    for (const auto& bone : bones) {
        auto pose = (bone.facial ? faceReader : bodyReader).readPose(bone.name);
        if (bone.facial) {
            const Quaternion offset{double(pose.location[0]) - faceHead.location[0],
                                    double(pose.location[1]) - faceHead.location[1],
                                    double(pose.location[2]) - faceHead.location[2], 0};
            const auto moved = multiply(multiply(delta, offset), undo);
            const auto rotated = multiply(delta, rotation(pose));
            pose.location[0] = static_cast<float>(bodyHead.location[0] + moved.x);
            pose.location[1] = static_cast<float>(bodyHead.location[1] + moved.y);
            pose.location[2] = static_cast<float>(bodyHead.location[2] + moved.z);
            pose.quaternion[0] = static_cast<float>(rotated.x);
            pose.quaternion[1] = static_cast<float>(rotated.y);
            pose.quaternion[2] = static_cast<float>(rotated.z);
            pose.quaternion[3] = static_cast<float>(rotated.w);
        }
        writer.writePose(bone.name, pose);
    }
}

void invoke(Address object, Address function, void* params) {
    if (!object || !function || !canInvoke()) {
        throw std::runtime_error("Rebirth is not ready for Unreal calls on this thread");
    }
    dispatch(object, function, params);
}

void destroyArray(Array& value) {
    if (value.data) freeMemory(value.data);
    value = {};
}

NativeFunction setNativeCallback(Address function, NativeFunction replacement) {
    if (!function) throw std::runtime_error("Missing reflected native function");
    auto slot = reinterpret_cast<PVOID volatile*>(function + nativeEntry);
    const auto previous = read<NativeFunction>(function, nativeEntry);
    if (!previous) throw std::runtime_error("Reflected function has no native callback");
    const auto swapped = InterlockedCompareExchangePointer(slot, reinterpret_cast<PVOID>(replacement),
                                                           reinterpret_cast<PVOID>(previous));
    if (swapped != reinterpret_cast<PVOID>(previous)) throw std::runtime_error("Native callback changed during setup");
    return previous;
}

void restoreNativeCallback(Address function, NativeFunction replacement, NativeFunction original) {
    auto slot = reinterpret_cast<PVOID volatile*>(function + nativeEntry);
    InterlockedCompareExchangePointer(slot, reinterpret_cast<PVOID>(original), reinterpret_cast<PVOID>(replacement));
}

}
