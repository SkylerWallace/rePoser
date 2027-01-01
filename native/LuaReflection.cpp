#include "LuaReflection.h"
#include "lauxlib.h"
#include "rebirth_addr.h"

#include <algorithm>
#include <array>
#include <deque>
#include <limits>
#include <new>
#include <stdexcept>
#include <string_view>
#include <type_traits>

namespace reposer {
namespace {

using namespace unreal;

constexpr auto objectTag = "rePoser.Object";
constexpr auto structTag = "rePoser.Struct";
constexpr auto nameTag = "rePoser.Name";
constexpr auto functionTag = "rePoser.Function";
constexpr auto propertyTag = "rePoser.Property";
constexpr auto arrayTag = "rePoser.Array";
constexpr auto combinedPoseTag = "rePoser.CombinedPose";

struct Object {
    Address pointer;
    std::int32_t index;
};

struct Structure {
    Object owner;
    Address type;
    Address value;
};

struct Method {
    Object owner;
    Address function;
};

struct ArrayView {
    Object owner;
    Property item;
    Address value;
};

struct CombinedPose {
    Object body;
    Object face;
    Object output;
    Name parent;
    std::vector<PoseBone> bones;
};

struct Inputs {
    std::deque<std::wstring> strings;
    std::deque<std::vector<std::max_align_t>> arrays;

    bool ownsBuffer(const void* buffer) const {
        return std::any_of(strings.begin(), strings.end(), [buffer](const auto& text) { return text.data() == buffer; }) ||
               std::any_of(arrays.begin(), arrays.end(), [buffer](const auto& array) { return array.data() == buffer; });
    }
};

template<class T>
T* check(lua_State* lua, int index, const char* tag) {
    return static_cast<T*>(luaL_checkudata(lua, index, tag));
}

template<class T>
T* test(lua_State* lua, int index, const char* tag) {
    return static_cast<T*>(luaL_testudata(lua, index, tag));
}

template<class T>
void push(lua_State* lua, const T& value, const char* tag) {
    auto target = lua_newuserdatauv(lua, sizeof(T), 0);
    std::memcpy(target, &value, sizeof(T));
    luaL_setmetatable(lua, tag);
}

template<int (*function)(lua_State*)>
int guarded(lua_State* lua) {
    try {
        return function(lua);
    } catch (const std::exception& failure) {
        return luaL_error(lua, "%s", failure.what());
    }
}

void pushString(lua_State* lua, const std::string& value) { lua_pushlstring(lua, value.data(), value.size()); }

std::string_view getString(lua_State* lua, int index) {
    std::size_t size{};
    const auto* text = luaL_checklstring(lua, index, &size);
    return {text, size};
}

Object reference(Address object) { return {object, read<std::int32_t>(object, 0x0C)}; }

bool alive(const Object& object) {
    return object.pointer && objectAt(object.index) == object.pointer;
}

Address object(lua_State* lua, int index) {
    if (lua_isnoneornil(lua, index)) return nullptr;
    const auto reference = check<Object>(lua, index, objectTag);
    if (!alive(*reference)) throw std::runtime_error("Rebirth object is no longer valid");
    return reference->pointer;
}

template<class T>
void pushNumber(lua_State* lua, const std::byte* value) {
    if constexpr (std::is_integral_v<T>) lua_pushinteger(lua, static_cast<lua_Integer>(read<T>(value)));
    else lua_pushnumber(lua, read<T>(value));
}

template<class T>
void getNumber(lua_State* lua, int index, Address value) {
    if constexpr (std::is_integral_v<T>) {
        const auto integer = luaL_checkinteger(lua, index);
        if (integer < static_cast<lua_Integer>(std::numeric_limits<T>::min()) ||
            (sizeof(T) < sizeof(lua_Integer) && integer > static_cast<lua_Integer>(std::numeric_limits<T>::max()))) {
            throw std::runtime_error("Number is outside the reflected property's range");
        }
        write(value, static_cast<T>(integer));
    } else {
        write(value, static_cast<T>(luaL_checknumber(lua, index)));
    }
}

void pushValue(lua_State*, Property, Address, Object owner = {}, bool element = false);
void getValue(lua_State*, int, Property, Address, Inputs*, bool element = false);

void verifyRange(Property field, int extent) {
    const auto size = field.size();
    const auto dimension = field.dimension();
    if (size <= 0 || dimension <= 0 || field.offset() < 0 || field.offset() > extent ||
        dimension > (extent - field.offset()) / size) {
        throw std::runtime_error("Invalid reflected property " + unreal::name(field.name()));
    }
}

void verifyArray(const Array& data) {
    if (data.capacity < data.count || data.count < 0 || data.count > 1'000'000 || (data.count && !data.data)) {
        throw std::runtime_error("Invalid reflected Unreal array");
    }
}

void pushStruct(lua_State* lua, Address type, Address value, Object owner) {
    if (owner.pointer) {
        push(lua, Structure{owner, type, value}, structTag);
        return;
    }
    lua_newtable(lua);
    const auto size = structureSize(type);
    for (auto base = type; base; base = super(base)) {
        for (auto field = firstProperty(base); field; field = {field.next()}) {
            verifyRange(field, size);
            pushValue(lua, field, value + field.offset());
            lua_setfield(lua, -2, unreal::name(field.name()).c_str());
        }
    }
}

void getStruct(lua_State* lua, int index, Address type, Address value, Inputs* inputs) {
    const auto size = structureSize(type);
    if (auto structure = test<Structure>(lua, index, structTag)) {
        if (!alive(structure->owner) || structure->type != type) throw std::runtime_error("Incompatible Unreal struct");
        if (value != structure->value) {
            // References can contain engine-owned allocations. Assign individual
            // fields through the same checked path as a Lua table.
            for (auto base = type; base; base = super(base)) {
                for (auto field = firstProperty(base); field; field = {field.next()}) {
                    verifyRange(field, size);
                    pushValue(lua, field, structure->value + field.offset(), structure->owner);
                    getValue(lua, -1, field, value + field.offset(), inputs);
                    lua_pop(lua, 1);
                }
            }
        }
        return;
    }
    luaL_checktype(lua, index, LUA_TTABLE);
    index = lua_absindex(lua, index);
    for (auto base = type; base; base = super(base)) {
        for (auto field = firstProperty(base); field; field = {field.next()}) {
            verifyRange(field, size);
            if (lua_getfield(lua, index, unreal::name(field.name()).c_str()) != LUA_TNIL) {
                getValue(lua, -1, field, value + field.offset(), inputs);
            }
            lua_pop(lua, 1);
        }
    }
}

void pushArray(lua_State* lua, Property inner, const Array& data) {
    verifyArray(data);
    lua_createtable(lua, data.count, 0);
    for (int index = 0; index < data.count; ++index) {
        pushValue(lua, inner, static_cast<Address>(data.data) + index * inner.size(), {}, true);
        lua_rawseti(lua, -2, index + 1);
    }
}

void pushValue(lua_State* lua, Property field, Address value, Object owner, bool element) {
    if (field.dimension() > 1 && !element) {
        pushArray(lua, field, {value, field.dimension(), field.dimension()});
        return;
    }
    const auto kind = field.kind();
    if (kind == "BoolProperty") lua_pushboolean(lua, field.boolean(value));
    else if (kind == "ByteProperty") pushNumber<std::uint8_t>(lua, value);
    else if (kind == "Int8Property") pushNumber<std::int8_t>(lua, value);
    else if (kind == "Int16Property") pushNumber<std::int16_t>(lua, value);
    else if (kind == "UInt16Property") pushNumber<std::uint16_t>(lua, value);
    else if (kind == "IntProperty") pushNumber<std::int32_t>(lua, value);
    else if (kind == "UInt32Property") pushNumber<std::uint32_t>(lua, value);
    else if (kind == "Int64Property") pushNumber<std::int64_t>(lua, value);
    else if (kind == "UInt64Property") pushNumber<std::uint64_t>(lua, value);
    else if (kind == "FloatProperty") pushNumber<float>(lua, value);
    else if (kind == "DoubleProperty") pushNumber<double>(lua, value);
    else if (kind == "EnumProperty") pushValue(lua, {field.detail()}, value, owner, true);
    else if (kind == "ObjectProperty" || kind == "ClassProperty" || kind == "InterfaceProperty") {
        pushObject(lua, read<Address>(value));
    } else if (kind == "WeakObjectProperty") {
        const auto serial = read<std::int32_t>(value, 4);
        pushObject(lua, serial ? objectAt(read<std::int32_t>(value), serial) : nullptr);
    } else if (kind == "NameProperty") push(lua, read<Name>(value), nameTag);
    else if (kind == "StrProperty") {
        const auto string = read<Array>(value);
        verifyArray(string);
        pushString(lua, string.count ? narrow({static_cast<const wchar_t*>(string.data), static_cast<std::size_t>(string.count - 1)}) : "");
    } else if (kind == "StructProperty") pushStruct(lua, field.detail(), value, owner);
    else if (kind == "ArrayProperty") {
        if (owner.pointer) push(lua, ArrayView{owner, {field.detail()}, value}, arrayTag);
        else pushArray(lua, {field.detail()}, read<Array>(value));
    } else lua_pushnil(lua);
}

void getValue(lua_State* lua, int index, Property field, Address value, Inputs* inputs, bool element) {
    index = lua_absindex(lua, index);
    const auto kind = field.kind();
    if (field.dimension() > 1 && !element) {
        luaL_checktype(lua, index, LUA_TTABLE);
        for (int item = 0; item < field.dimension(); ++item) {
            if (lua_rawgeti(lua, index, item + 1) != LUA_TNIL) {
                getValue(lua, -1, field, value + item * field.size(), inputs, true);
            }
            lua_pop(lua, 1);
        }
    } else if (kind == "BoolProperty") field.setBoolean(value, lua_toboolean(lua, index) != 0);
    else if (kind == "ByteProperty") getNumber<std::uint8_t>(lua, index, value);
    else if (kind == "Int8Property") getNumber<std::int8_t>(lua, index, value);
    else if (kind == "Int16Property") getNumber<std::int16_t>(lua, index, value);
    else if (kind == "UInt16Property") getNumber<std::uint16_t>(lua, index, value);
    else if (kind == "IntProperty") getNumber<std::int32_t>(lua, index, value);
    else if (kind == "UInt32Property") getNumber<std::uint32_t>(lua, index, value);
    else if (kind == "Int64Property") getNumber<std::int64_t>(lua, index, value);
    else if (kind == "UInt64Property") getNumber<std::uint64_t>(lua, index, value);
    else if (kind == "FloatProperty") getNumber<float>(lua, index, value);
    else if (kind == "DoubleProperty") getNumber<double>(lua, index, value);
    else if (kind == "EnumProperty") getValue(lua, index, {field.detail()}, value, inputs, true);
    else if (kind == "ObjectProperty" || kind == "ClassProperty") write(value, object(lua, index));
    else if (kind == "NameProperty") {
        const auto existing = test<Name>(lua, index, nameTag);
        write(value, existing ? *existing : makeName(widen(getString(lua, index))));
    } else if (kind == "StructProperty") getStruct(lua, index, field.detail(), value, inputs);
    else if (kind == "StrProperty" && inputs) {
        const auto& text = inputs->strings.emplace_back(widen(getString(lua, index)));
        const auto count = static_cast<std::int32_t>(text.size() + 1);
        write(value, Array{const_cast<wchar_t*>(text.c_str()), count, count});
    } else if (kind == "ArrayProperty" && inputs) {
        luaL_checktype(lua, index, LUA_TTABLE);
        const auto count = lua_rawlen(lua, index);
        const auto inner = Property{field.detail()};
        if (count > 65'536 || !inner || inner.size() <= 0 || inner.size() > 65'536) {
            throw std::runtime_error("Unsupported array size for Unreal call");
        }
        const auto bytes = count * inner.size();
        auto& storage = inputs->arrays.emplace_back((bytes + sizeof(std::max_align_t) - 1) / sizeof(std::max_align_t));
        auto buffer = reinterpret_cast<Address>(storage.data());
        if (bytes) std::memset(buffer, 0, bytes);
        for (std::size_t item = 0; item < count; ++item) {
            lua_rawgeti(lua, index, item + 1);
            getValue(lua, -1, inner, buffer + item * inner.size(), inputs, true);
            lua_pop(lua, 1);
        }
        write(value, Array{buffer, static_cast<std::int32_t>(count), static_cast<std::int32_t>(count)});
    } else throw std::runtime_error("Cannot assign Unreal property " + unreal::name(field.name()) + " (" + kind + ")");
}

void destroyValue(Property field, Address value, const Inputs& inputs, bool element = false) {
    if (field.dimension() > 1 && !element) {
        for (int item = 0; item < field.dimension(); ++item) {
            destroyValue(field, value + item * field.size(), inputs, true);
        }
        return;
    }
    const auto kind = field.kind();
    if (kind == "StrProperty") {
        auto string = read<Array>(value);
        if (!inputs.ownsBuffer(string.data)) destroyArray(string);
    } else if (kind == "ArrayProperty") {
        auto array = read<Array>(value);
        verifyArray(array);
        const auto inner = Property{field.detail()};
        for (int i = 0; i < array.count; ++i) {
            destroyValue(inner, static_cast<Address>(array.data) + i * inner.size(), inputs, true);
        }
        if (!inputs.ownsBuffer(array.data)) destroyArray(array);
    } else if (kind == "StructProperty") {
        const auto type = field.detail();
        for (auto base = type; base; base = super(base)) {
            for (auto member = firstProperty(base); member; member = {member.next()}) {
                verifyRange(member, structureSize(type));
                destroyValue(member, value + member.offset(), inputs);
            }
        }
    }
}

class Parameters {
public:
    struct Output { Property field; int table; };
    alignas(16) std::array<std::byte, 4096> data{};
    Inputs inputs;
    std::vector<Output> output;
    bool invoked{};

    ~Parameters() {
        if (!invoked) return;
        for (const auto& result : output) {
            try { destroyValue(result.field, data.data() + result.field.offset(), inputs); }
            catch (const std::exception&) { }
        }
    }
};

int callFunction(lua_State* lua) {
    const auto method = check<Method>(lua, 1, functionTag);
    const auto target = object(lua, 2);
    if (target != method->owner.pointer || !alive(method->owner)) throw std::runtime_error("Invalid Unreal method target");
    const auto size = parameterSize(method->function);
    Parameters params;
    if (static_cast<std::size_t>(size) > params.data.size()) throw std::runtime_error("Oversized Unreal parameters");
    constexpr std::uint64_t parm = 0x80, out = 0x100, returned = 0x400, constParm = 0x2;
    int index = 3;
    Property returnValue{};
    for (auto field = firstProperty(method->function); field; field = {field.next()}) {
        const auto flags = field.flags();
        if (!(flags & parm)) continue;
        verifyRange(field, size);
        if (flags & returned) {
            returnValue = field;
            params.output.push_back({field, 0});
        } else {
            if ((flags & out) && !(flags & constParm)) {
                params.output.push_back({field, lua_istable(lua, index) ? index : 0});
                // Output-only arrays start empty and receive engine-owned data.
                if (field.kind() != "ArrayProperty" && !lua_isnoneornil(lua, index)) {
                    getValue(lua, index, field, params.data.data() + field.offset(), &params.inputs);
                }
            } else if (!lua_isnoneornil(lua, index)) {
                getValue(lua, index, field, params.data.data() + field.offset(), &params.inputs);
            }
            ++index;
        }
    }
    invoke(target, method->function, params.data.data());
    params.invoked = true;
    for (const auto& result : params.output) {
        if (!result.table) continue;
        pushValue(lua, result.field, params.data.data() + result.field.offset());
        if (lua_istable(lua, -1)) {
            lua_pushnil(lua);
            while (lua_next(lua, -2)) {
                lua_pushvalue(lua, -2);
                lua_pushvalue(lua, -2);
                lua_settable(lua, result.table);
                lua_pop(lua, 1);
            }
        }
        lua_pop(lua, 1);
    }
    if (!returnValue) return 0;
    pushValue(lua, returnValue, params.data.data() + returnValue.offset());
    return 1;
}

int isValid(lua_State* lua) {
    if (const auto value = test<Object>(lua, 1, objectTag)) lua_pushboolean(lua, alive(*value));
    else if (const auto method = test<Method>(lua, 1, functionTag)) lua_pushboolean(lua, alive(method->owner) && valid(method->function));
    else lua_pushboolean(lua, false);
    return 1;
}

int methodIndex(lua_State* lua) {
    if (getString(lua, 2) == "IsValid") lua_pushcfunction(lua, isValid);
    else lua_pushnil(lua);
    return 1;
}

int fullName(lua_State* lua) { pushString(lua, unreal::fullName(object(lua, 1))); return 1; }
int address(lua_State* lua) { lua_pushinteger(lua, reinterpret_cast<lua_Integer>(object(lua, 1))); return 1; }
int isClass(lua_State* lua) { lua_pushboolean(lua, unreal::isClass(object(lua, 1))); return 1; }
int isA(lua_State* lua) { lua_pushboolean(lua, unreal::isA(object(lua, 1), object(lua, 2))); return 1; }
int isChildOf(lua_State* lua) {
    const auto cls = object(lua, 1);
    lua_pushboolean(lua, unreal::isClass(cls) && childOf(cls, object(lua, 2)));
    return 1;
}
int getWorld(lua_State* lua) { pushObject(lua, objectWorld(object(lua, 1))); return 1; }
int getDefault(lua_State* lua) {
    const auto cls = object(lua, 1);
    pushObject(lua, unreal::isClass(cls) ? defaultObject(cls) : nullptr);
    return 1;
}

float numberField(lua_State* lua, int index, const char* field) {
    lua_getfield(lua, index, field);
    const auto value = static_cast<float>(luaL_checknumber(lua, -1));
    lua_pop(lua, 1);
    return value;
}

int spawnActor(lua_State* lua) {
    const float location[]{numberField(lua, 3, "X"), numberField(lua, 3, "Y"), numberField(lua, 3, "Z")};
    const float rotation[]{numberField(lua, 4, "Pitch"), numberField(lua, 4, "Yaw"), numberField(lua, 4, "Roll")};
    pushObject(lua, spawn(object(lua, 1), object(lua, 2), location, rotation));
    return 1;
}

int objectName(lua_State* lua) {
    push(lua, read<Name>(object(lua, 1), 0x18), nameTag);
    return 1;
}

int objectEqual(lua_State* lua) {
    const auto left = check<Object>(lua, 1, objectTag);
    const auto right = check<Object>(lua, 2, objectTag);
    lua_pushboolean(lua, left->pointer == right->pointer && left->index == right->index);
    return 1;
}

int propertyName(lua_State* lua) { push(lua, check<Property>(lua, 1, propertyTag)->name(), nameTag); return 1; }

int properties(lua_State* lua) {
    const auto structure = object(lua, 1);
    luaL_checktype(lua, 2, LUA_TFUNCTION);
    if (!unreal::isA(structure, reinterpret_cast<Address>(rebirth_addr::live_find_class("Struct")))) {
        throw std::runtime_error("Expected Unreal struct metadata");
    }
    for (auto field = firstProperty(structure); field; field = {field.next()}) {
        lua_pushvalue(lua, 2);
        push(lua, field, propertyTag);
        lua_call(lua, 1, 0);
    }
    return 0;
}

int objectIndex(lua_State* lua) {
    const auto key = getString(lua, 2);
    static const luaL_Reg methods[] = {
        {"IsValid", isValid}, {"GetFName", guarded<objectName>}, {"GetFullName", guarded<fullName>},
        {"GetAddress", guarded<address>}, {"IsA", guarded<isA>}, {"IsAnyClass", guarded<isClass>},
        {"IsChildOf", guarded<isChildOf>}, {"GetCDO", guarded<getDefault>}, {"GetWorld", guarded<getWorld>},
        {"SpawnActor", guarded<spawnActor>}, {"ForEachProperty", guarded<properties>}, {nullptr, nullptr},
    };
    for (const auto* method = methods; method->name; ++method) {
        if (key == method->name) { lua_pushcfunction(lua, method->func); return 1; }
    }
    const auto target = object(lua, 1);
    if (auto field = findProperty(type(target), key)) {
        verifyRange(field, structureSize(type(target)));
        pushValue(lua, field, target + field.offset(), reference(target));
    }
    else if (auto function = findFunction(target, key)) push(lua, Method{reference(target), function}, functionTag);
    else lua_pushnil(lua);
    return 1;
}

int objectWrite(lua_State* lua) {
    const auto target = object(lua, 1);
    const auto key = getString(lua, 2);
    auto field = findProperty(type(target), key);
    if (!field) throw std::runtime_error("Missing Unreal property " + std::string(key));
    verifyRange(field, structureSize(type(target)));
    getValue(lua, 3, field, target + field.offset(), nullptr);
    return 0;
}

int structureIndex(lua_State* lua) {
    const auto structure = check<Structure>(lua, 1, structTag);
    if (!alive(structure->owner)) throw std::runtime_error("Unreal property owner was destroyed");
    const auto field = findProperty(structure->type, getString(lua, 2));
    if (field) {
        verifyRange(field, structureSize(structure->type));
        pushValue(lua, field, structure->value + field.offset(), structure->owner);
    } else lua_pushnil(lua);
    return 1;
}

int structureWrite(lua_State* lua) {
    const auto structure = check<Structure>(lua, 1, structTag);
    if (!alive(structure->owner)) throw std::runtime_error("Unreal property owner was destroyed");
    const auto key = getString(lua, 2);
    const auto field = findProperty(structure->type, key);
    if (!field) throw std::runtime_error("Missing Unreal struct property " + std::string(key));
    verifyRange(field, structureSize(structure->type));
    getValue(lua, 3, field, structure->value + field.offset(), nullptr);
    return 0;
}

Array getArray(const ArrayView& view) {
    if (!alive(view.owner)) throw std::runtime_error("Unreal array owner was destroyed");
    auto array = read<Array>(view.value);
    verifyArray(array);
    return array;
}

int arrayLength(lua_State* lua) { lua_pushinteger(lua, getArray(*check<ArrayView>(lua, 1, arrayTag)).count); return 1; }

int arrayIndex(lua_State* lua) {
    if (lua_type(lua, 2) == LUA_TSTRING) {
        if (getString(lua, 2) == "GetArrayNum") lua_pushcfunction(lua, guarded<arrayLength>);
        else lua_pushnil(lua);
        return 1;
    }
    const auto view = check<ArrayView>(lua, 1, arrayTag);
    const auto array = getArray(*view);
    const auto index = luaL_checkinteger(lua, 2);
    if (index < 1 || index > array.count) lua_pushnil(lua);
    else pushValue(lua, view->item, static_cast<Address>(array.data) + (index - 1) * view->item.size(), view->owner, true);
    return 1;
}

int nameString(lua_State* lua) { pushString(lua, unreal::name(*check<Name>(lua, 1, nameTag))); return 1; }
int nameFromString(lua_State* lua) { push(lua, makeName(widen(getString(lua, 1))), nameTag); return 1; }
int cinematicRequest(lua_State* lua) {
    const auto id = *check<Name>(lua, 1, nameTag);
    const auto region = lua_isnoneornil(lua, 4) ? Name{} : *check<Name>(lua, 4, nameTag);
    const int ticket = static_cast<int>(luaL_optinteger(lua, 5, -1));
    Name original{};
    const auto location = lua_isnoneornil(lua, 6) ? Name{} : *check<Name>(lua, 6, nameTag);
    lua_pushinteger(lua, cinematic(id, getString(lua, 2), object(lua, 3), region, ticket, original, location));
    if (original.index) {
        push(lua, original, nameTag);
        return 2;
    }
    return 1;
}
int prepareCombinedPose(lua_State* lua) {
    const auto body = reference(object(lua, 1));
    const auto face = reference(object(lua, 2));
    const auto output = reference(object(lua, 3));
    const auto parent = *check<Name>(lua, 4, nameTag);
    luaL_checktype(lua, 5, LUA_TTABLE);
    const auto count = lua_rawlen(lua, 5);
    auto* pose = new (lua_newuserdatauv(lua, sizeof(CombinedPose), 0)) CombinedPose{body, face, output, parent, {}};
    luaL_setmetatable(lua, combinedPoseTag);
    pose->bones.reserve(count);
    for (std::size_t i = 1; i <= count; ++i) {
        lua_rawgeti(lua, 5, i);
        lua_getfield(lua, -1, "name");
        const auto name = *check<Name>(lua, -1, nameTag);
        lua_getfield(lua, -2, "facial");
        pose->bones.push_back({name, lua_toboolean(lua, -1) != 0});
        lua_pop(lua, 3);
    }
    return 1;
}

int applyCombinedPose(lua_State* lua) {
    const auto pose = check<CombinedPose>(lua, 1, combinedPoseTag);
    if (!alive(pose->body) || !alive(pose->face) || !alive(pose->output)) {
        throw std::runtime_error("Combined preview is unavailable");
    }
    combinePose(pose->body.pointer, pose->face.pointer, pose->output.pointer, pose->parent, pose->bones);
    return 0;
}

int destroyCombinedPose(lua_State* lua) {
    check<CombinedPose>(lua, 1, combinedPoseTag)->~CombinedPose();
    return 0;
}

int findObject(lua_State* lua) { pushObject(lua, find(std::string(getString(lua, 1)))); return 1; }
int player(lua_State* lua) { pushObject(lua, playerController()); return 1; }

int findClass(lua_State* lua) {
    const auto name = std::string(getString(lua, 1));
    pushObject(lua, reinterpret_cast<Address>(rebirth_addr::live_find_class(name.c_str())));
    return 1;
}

int findObjects(lua_State* lua) {
    const auto name = std::string(getString(lua, 1));
    const auto cls = reinterpret_cast<Address>(rebirth_addr::live_find_class(name.c_str()));
    const auto matches = objects(cls);
    lua_createtable(lua, static_cast<int>(matches.size()), 0);
    lua_Integer index = 1;
    for (const auto match : matches) { pushObject(lua, match); lua_rawseti(lua, -2, index++); }
    return 1;
}

void metatable(lua_State* lua, const char* name, const luaL_Reg* methods, bool selfIndex = false) {
    luaL_newmetatable(lua, name);
    luaL_setfuncs(lua, methods, 0);
    if (selfIndex) { lua_pushvalue(lua, -1); lua_setfield(lua, -2, "__index"); }
    lua_pop(lua, 1);
}

}

void pushObject(lua_State* lua, unreal::Address target) {
    if (target) push(lua, reference(target), objectTag);
    else lua_pushnil(lua);
}

unreal::Address checkedObject(lua_State* lua, int index) { return object(lua, index); }

void registerReflection(lua_State* lua) {
    const luaL_Reg objectMethods[] = {{"__index", guarded<objectIndex>}, {"__newindex", guarded<objectWrite>},
                                     {"__eq", objectEqual}, {"__tostring", guarded<fullName>}, {nullptr, nullptr}};
    const luaL_Reg structureMethods[] = {{"__index", guarded<structureIndex>}, {"__newindex", guarded<structureWrite>}, {nullptr, nullptr}};
    const luaL_Reg nameMethods[] = {{"ToString", guarded<nameString>}, {"__tostring", guarded<nameString>}, {nullptr, nullptr}};
    const luaL_Reg functionMethods[] = {{"__index", guarded<methodIndex>}, {"__call", guarded<callFunction>}, {nullptr, nullptr}};
    const luaL_Reg arrayMethods[] = {{"__index", guarded<arrayIndex>}, {"__len", guarded<arrayLength>}, {nullptr, nullptr}};
    const luaL_Reg propertyMethods[] = {{"GetFName", guarded<propertyName>}, {nullptr, nullptr}};
    const luaL_Reg combinedPoseMethods[] = {{"__gc", destroyCombinedPose}, {nullptr, nullptr}};
    metatable(lua, objectTag, objectMethods);
    metatable(lua, structTag, structureMethods);
    metatable(lua, nameTag, nameMethods, true);
    metatable(lua, functionTag, functionMethods);
    metatable(lua, arrayTag, arrayMethods);
    metatable(lua, propertyTag, propertyMethods, true);
    metatable(lua, combinedPoseTag, combinedPoseMethods);
    lua_register(lua, "FName", guarded<nameFromString>);
    lua_register(lua, "CinematicRequest", guarded<cinematicRequest>);
    lua_register(lua, "PrepareCombinedPose", guarded<prepareCombinedPose>);
    lua_register(lua, "ApplyCombinedPose", guarded<applyCombinedPose>);
    lua_register(lua, "FindObject", guarded<findObject>);
    lua_register(lua, "FindClass", guarded<findClass>);
    lua_register(lua, "FindObjects", guarded<findObjects>);
    lua_register(lua, "GetPlayerController", guarded<player>);
}

}
