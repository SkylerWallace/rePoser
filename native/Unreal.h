#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string>
#include <string_view>
#include <vector>

namespace reposer::unreal {

using Address = std::byte*;
using NativeFunction = void(*)(Address, void*, void*);

struct Name {
    std::uint32_t index;
    std::uint32_t number;
};

struct PoseBone {
    Name name;
    bool facial;
};

struct Array {
    void* data;
    std::int32_t count;
    std::int32_t capacity;
};

struct Property {
    Address field;
    Address next() const;
    Address type() const;
    Name name() const;
    std::string kind() const;
    int dimension() const;
    int size() const;
    int offset() const;
    std::uint64_t flags() const;
    Address detail() const;
    Address secondDetail() const;
    bool boolean(const std::byte* value) const;
    void setBoolean(std::byte* value, bool enabled) const;
    explicit operator bool() const { return field != nullptr; }
};

template<class T>
T read(const std::byte* address, std::size_t offset = 0) {
    T value{};
    if (address) std::memcpy(&value, address + offset, sizeof(value));
    return value;
}

template<class T>
void write(Address address, const T& value) {
    std::memcpy(address, &value, sizeof(value));
}

void resolve();
std::uint32_t gameThread();
bool canInvoke();
int cinematic(Name scene, std::string_view action, Address table, Name region, int ticket, Name& original, Name location);
bool valid(Address object);
std::string name(Name value);
std::string shortName(Address object);
std::string fullName(Address object);
std::string narrow(std::wstring_view value);
std::wstring widen(std::string_view value);
Address type(Address object);
Address super(Address structure);
Address outer(Address object);
bool childOf(Address structure, Address parent);
bool isA(Address object, Address cls);
bool isClass(Address object);
Address find(const std::string& path);
Address defaultObject(Address cls);
std::vector<Address> objects(Address cls, bool exact = false);
Address objectAt(std::int32_t index, std::int32_t serial = 0);
Address findFunction(Address object, std::string_view name);
Property firstProperty(Address structure);
Property findProperty(Address structure, std::string_view name);
int structureSize(Address structure);
int parameterSize(Address function);
Address objectWorld(Address object);
Address playerController();
Address spawn(Address world, Address cls, const float (&location)[3], const float (&rotation)[3]);
Name makeName(std::wstring_view value);
void combinePose(Address body, Address face, Address output, Name parent, const std::vector<PoseBone>& bones);
void invoke(Address object, Address function, void* params);
void destroyArray(Array& value);
NativeFunction setNativeCallback(Address function, NativeFunction replacement);
void restoreNativeCallback(Address function, NativeFunction replacement, NativeFunction original);

}
