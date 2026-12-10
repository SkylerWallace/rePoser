#include "Mapping.h"
#include "Unreal.h"

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <Windows.h>

#include <fstream>
#include <limits>
#include <stdexcept>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

namespace reposer {
namespace {

using unreal::Address;
using unreal::Property;

constexpr std::uint16_t magic = 0x30c4;
constexpr std::uint8_t version = 4; // UTF-8 name lengths and explicit enum values.
constexpr std::size_t enumNamesOffset = 0x40; // UEnum::Names in the UE4.26 layout.

enum class Kind : std::uint8_t {
    Byte, Bool, Int, Float, Object, Name, Delegate, Double, Array, Struct, Str,
    Text, Interface, MulticastDelegate, WeakObject, LazyObject, AssetObject,
    SoftObject, UInt64, UInt32, UInt16, Int64, Int16, Int8, Map, Set, Enum,
    FieldPath, Unknown = 0xff,
};

class Bytes {
public:
    template<class T>
    void put(T value) {
        const auto* first = reinterpret_cast<const char*>(&value);
        data.insert(data.end(), first, first + sizeof(value));
    }

    void append(const Bytes& other) {
        data.insert(data.end(), other.data.begin(), other.data.end());
    }

    void append(std::string_view value) {
        data.insert(data.end(), value.begin(), value.end());
    }

    std::vector<char> data;
};

class NameTable {
public:
    std::int32_t add(std::string value) {
        if (value.empty()) return -1;
        if (value.size() > std::numeric_limits<std::uint16_t>::max()) {
            throw std::runtime_error("An Unreal mapping name exceeded the file format limit");
        }
        const auto index = static_cast<std::int32_t>(entries_.size());
        const auto result = indices_.emplace(value, index);
        if (result.second) entries_.push_back(std::move(value));
        return result.first->second;
    }

    std::int32_t object(Address value) {
        return value ? add(unreal::shortName(value)) : -1;
    }

    void writeTo(Bytes& target) const {
        target.put(static_cast<std::uint32_t>(entries_.size()));
        for (const auto& entry : entries_) {
            target.put(static_cast<std::uint16_t>(entry.size()));
            target.append(entry);
        }
    }

private:
    std::vector<std::string> entries_;
    std::unordered_map<std::string, std::int32_t> indices_;
};

Kind propertyKind(std::string_view name) {
    static const std::unordered_map<std::string_view, Kind> kinds{
        {"ByteProperty", Kind::Byte}, {"BoolProperty", Kind::Bool}, {"IntProperty", Kind::Int},
        {"FloatProperty", Kind::Float}, {"ObjectProperty", Kind::Object},
        {"ObjectPtrProperty", Kind::Object}, {"ClassProperty", Kind::Object},
        {"ClassPtrProperty", Kind::Object}, {"NameProperty", Kind::Name},
        {"DelegateProperty", Kind::Delegate}, {"DoubleProperty", Kind::Double},
        {"ArrayProperty", Kind::Array}, {"StructProperty", Kind::Struct}, {"StrProperty", Kind::Str},
        {"TextProperty", Kind::Text}, {"InterfaceProperty", Kind::Interface},
        {"MulticastDelegateProperty", Kind::MulticastDelegate},
        {"MulticastInlineDelegateProperty", Kind::MulticastDelegate},
        {"MulticastSparseDelegateProperty", Kind::MulticastDelegate},
        {"WeakObjectProperty", Kind::WeakObject}, {"LazyObjectProperty", Kind::LazyObject},
        {"AssetObjectProperty", Kind::AssetObject}, {"AssetClassProperty", Kind::AssetObject},
        {"SoftObjectProperty", Kind::SoftObject}, {"SoftClassProperty", Kind::SoftObject},
        {"UInt64Property", Kind::UInt64}, {"UInt32Property", Kind::UInt32},
        {"UInt16Property", Kind::UInt16}, {"Int64Property", Kind::Int64},
        {"Int16Property", Kind::Int16}, {"Int8Property", Kind::Int8},
        {"MapProperty", Kind::Map}, {"SetProperty", Kind::Set}, {"EnumProperty", Kind::Enum},
        {"FieldPathProperty", Kind::FieldPath},
    };
    const auto it = kinds.find(name);
    return it == kinds.end() ? Kind::Unknown : it->second;
}

void writeType(Bytes& target, NameTable& names, Property property, int depth = 0) {
    if (!property || depth == 16) {
        target.put(Kind::Unknown);
        return;
    }
    const auto kind = propertyKind(property.kind());
    if (kind == Kind::Byte && property.detail()) {
        target.put(Kind::Enum);
        target.put(Kind::Byte);
        target.put(names.object(property.detail()));
        return;
    }
    if (kind == Kind::Enum && !property.secondDetail()) {
        writeType(target, names, {property.detail()}, depth + 1);
        return;
    }

    target.put(kind);
    switch (kind) {
        case Kind::Struct:
            target.put(names.object(property.detail()));
            break;
        case Kind::Array:
        case Kind::Set:
            writeType(target, names, {property.detail()}, depth + 1);
            break;
        case Kind::Map:
            writeType(target, names, {property.detail()}, depth + 1);
            writeType(target, names, {property.secondDetail()}, depth + 1);
            break;
        case Kind::Enum:
            writeType(target, names, {property.detail()}, depth + 1);
            target.put(names.object(property.secondDetail()));
            break;
        default:
            break;
    }
}

struct EnumEntry {
    unreal::Name name;
    std::int64_t value;
};
static_assert(sizeof(EnumEntry) == 16);

Bytes writeEnums(NameTable& names, const std::vector<Address>& enums) {
    Bytes body;
    std::unordered_set<std::int32_t> written;
    for (auto object : enums) {
        const auto index = names.object(object);
        if (index < 0 || !written.insert(index).second) continue;
        const auto array = unreal::read<unreal::Array>(object, enumNamesOffset);
        if (array.count < 0 || array.count > array.capacity ||
            array.count > std::numeric_limits<std::uint16_t>::max() ||
            (array.count > 0 && !array.data)) {
            throw std::runtime_error("Invalid reflected enum in the Rebirth asset mapping");
        }
        body.put(index);
        body.put(static_cast<std::uint16_t>(array.count));
        const auto* data = static_cast<const std::byte*>(array.data);
        for (int i = 0; i < array.count; ++i) {
            const auto entry = unreal::read<EnumEntry>(data, sizeof(EnumEntry) * i);
            auto name = unreal::name(entry.name);
            if (const auto separator = name.rfind("::"); separator != std::string::npos) {
                name.erase(0, separator + 2);
            }
            body.put(entry.value);
            body.put(names.add(std::move(name)));
        }
    }
    Bytes bytes;
    bytes.put(static_cast<std::uint32_t>(written.size()));
    bytes.append(body);
    return bytes;
}

Bytes writeStructures(NameTable& names, const std::vector<Address>& structures) {
    Bytes body;
    std::unordered_set<std::int32_t> written;
    for (auto structure : structures) {
        const auto index = names.object(structure);
        if (index < 0 || !written.insert(index).second) continue;

        // Schema indices follow the declared property chain. Static arrays occupy
        // consecutive indices. Inheritance is recorded separately from this chain.
        Bytes fields;
        int fieldCount = 0;
        int schemaSize = 0;
        for (auto property = unreal::firstProperty(structure); property; property = {property.next()}) {
            const int width = property.dimension();
            if (++fieldCount > 4096 || width <= 0 || width > 255 ||
                schemaSize + width > std::numeric_limits<std::uint16_t>::max()) {
                throw std::runtime_error("Invalid reflected property in the Rebirth asset mapping");
            }
            const auto fieldName = names.add(unreal::name(property.name()));
            if (fieldName < 0) {
                throw std::runtime_error("A reflected property has no name in the Rebirth asset mapping");
            }
            fields.put(static_cast<std::uint16_t>(schemaSize));
            fields.put(static_cast<std::uint8_t>(width));
            fields.put(fieldName);
            writeType(fields, names, property);
            schemaSize += width;
        }
        body.put(index);
        body.put(names.object(unreal::super(structure)));
        body.put(static_cast<std::uint16_t>(schemaSize));
        body.put(static_cast<std::uint16_t>(fieldCount));
        body.append(fields);
    }
    Bytes bytes;
    bytes.put(static_cast<std::uint32_t>(written.size()));
    bytes.append(body);
    return bytes;
}

void publish(const std::filesystem::path& output, const Bytes& payload) {
    if (payload.data.size() > std::numeric_limits<std::uint32_t>::max()) {
        throw std::runtime_error("The Rebirth asset mapping exceeds the file format limit");
    }
    const auto size = static_cast<std::uint32_t>(payload.data.size());
    Bytes header;
    header.put(magic);
    header.put(version);
    header.put(std::uint32_t{0}); // Package versioning is supplied by the Rebirth asset reader.
    header.put(std::uint8_t{0}); // Uncompressed payload.
    header.put(size);
    header.put(size);

    auto temporary = output;
    temporary += L".tmp";
    try {
        std::ofstream file(temporary, std::ios::binary | std::ios::trunc);
        file.write(header.data.data(), static_cast<std::streamsize>(header.data.size()));
        file.write(payload.data.data(), static_cast<std::streamsize>(payload.data.size()));
        file.close();
        if (!file) throw std::runtime_error("Could not write the Rebirth asset mapping");
        if (!MoveFileExW(temporary.c_str(), output.c_str(), MOVEFILE_REPLACE_EXISTING)) {
            throw std::runtime_error("Could not publish the Rebirth asset mapping");
        }
    } catch (...) {
        std::error_code error;
        std::filesystem::remove(temporary, error);
        throw;
    }
}

}

void writeMapping(const std::filesystem::path& output) {
    const auto classType = unreal::find("/Script/CoreUObject.Class");
    const auto structType = unreal::find("/Script/CoreUObject.ScriptStruct");
    const auto enumType = unreal::find("/Script/CoreUObject.Enum");
    if (!classType || !structType || !enumType) {
        throw std::runtime_error("Rebirth reflection is unavailable for asset mapping");
    }
    auto structures = unreal::objects(classType, true);
    const auto scripts = unreal::objects(structType, true);
    const auto enums = unreal::objects(enumType, true);
    if (structures.empty() || scripts.empty() || enums.empty()) {
        throw std::runtime_error("Rebirth reflection is not ready for asset mapping");
    }
    structures.insert(structures.end(), scripts.begin(), scripts.end());

    NameTable names;
    const auto enumData = writeEnums(names, enums);
    const auto structureData = writeStructures(names, structures);
    Bytes payload;
    names.writeTo(payload);
    payload.append(enumData);
    payload.append(structureData);
    publish(output, payload);
}

}
