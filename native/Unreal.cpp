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
