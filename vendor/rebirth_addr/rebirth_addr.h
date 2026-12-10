// rebirth_addr.h - find FINAL FANTASY VII REBIRTH functions and globals by name on any build of
// the game (Steam or Epic Games Store, 1.004, 1.005 and later patches) without per-build address
// tables.
//
// Compile lib/src/rebirth_addr.cpp into your mod. C++17, Windows SDK only, MIT licence.
//
//   * Ask by name ("ue.UObject.ProcessEvent"), not by address.
//   * Each name has a rule: a short program that finds it in the running exe from things that
//     survive a patch. Reflected game code goes by the names in the game's own registration
//     tables (class, function and natives names); everything else by a string it uses or a short
//     byte pattern, with the address read from the instruction that uses it.
//   * A rule must end on exactly one candidate, and it checks what it finds on the way (a class
//     name, a function's parameter size, the bytes of the instruction it reads). Otherwise you
//     get a Status with a reason, and no address. It refuses rather than guesses.
//   * It reads the exe image only (code, .rdata, .pdata), so it works at DLL start, before the
//     engine has made any objects. Nothing here writes to game memory.
//   * All names resolve together in one batch the first time you ask (a few passes over the
//     image), and are cached.
//
// Two copies of this library in one DLL (your own and one inside another static library) must be
// built under different namespaces: /DREBIRTH_ADDR_NAMESPACE=mylib_addr.
#pragma once
#include <cstddef>
#include <cstdint>

#ifndef REBIRTH_ADDR_NAMESPACE
#define REBIRTH_ADDR_NAMESPACE rebirth_addr
#endif

namespace REBIRTH_ADDR_NAMESPACE {

constexpr int kVersionMajor = 2, kVersionMinor = 0, kVersionPatch = 0;

// Executable identities used by the host to select supported builds.
enum class Build : uint8_t { Unknown, Steam_1_005, Epic_1_005 };

enum class Status : uint8_t {
    Ok,            // found and verified
    NotInMap,      // the map has no such name
    CheckFailed,   // found, but a check failed (another mod hooked or patched it): treat as absent
    Ambiguous,     // the rule ended on more than one candidate
    NotFound,      // the rule ended on no candidate (the detail names the step)
    BadPattern,    // a pattern or rule text could not be parsed
};

enum class How : uint8_t { Map, Pattern };

struct Result {
    uintptr_t address = 0;       // absolute address in this process; 0 unless status == Ok
    Status status = Status::NotFound;
    How how = How::Map;
    const char* detail = "";     // short reason, for the mod's log (static storage)
    explicit operator bool() const { return status == Status::Ok; }
};

// The running exe is used by default. bind_module points the library at another loaded image
// (the offline tests map exes into memory) and drops every cached result. Call it before any
// other function, or not at all; it is not safe against calls running on other threads.
void bind_module(uintptr_t image_base);

// Steam_1_005 or Epic_1_005 when the exe's PE header (timestamp, SizeOfImage, size of .text)
// is one of those; Unknown otherwise. Names resolve either way.
Build current_build();
const char* build_name(Build);
const char* status_name(Status);

// Look up a map entry by name.
// allow_hooked: a function that starts with a jump (another mod's detour) is CheckFailed
// unless you pass true. Pass true only if you just call the function (and go through the other
// mod's hook), never when you will hook or patch it yourself.
Result resolve(const char* name, bool allow_hooked = false);

// Resolve every entry now (the first resolve() does this anyway). Returns how many resolved;
// *milliseconds gets the time it took, when given. Thread-safe.
size_t resolve_all(double* milliseconds = nullptr);

// resolve(); if the name is missing from the map, scan .text for a pattern instead.
// Pattern text: IDA style, "48 89 5C 24 ?? 57". offset is added to the hit; if rel32_at >= 0,
// the rel32 at hit + rel32_at is followed (call/jmp/lea target), after the offset is added.
Result resolve_or_scan(const char* name, const char* pattern = nullptr, int offset = 0,
                       int rel32_at = -1);

// Scan .text alone (no map). The scan returns a hit only when the pattern matches exactly once.
Result scan(const char* pattern, int offset = 0, int rel32_at = -1);
// Resolve independent unique .text signatures in one pass. Results follow input order.
// When supplied, each call target restricts its signature to E8 instructions calling it.
void scan_batch(const char* const* patterns, Result* results, size_t count,
                const uintptr_t* call_targets = nullptr);

// Run your own rule (the language is in docs/RULES.md). Not cached. For several rules at once,
// run_rules shares the passes over the image between them.
Result run_rule(const char* rule);
void run_rules(const char* const* rules, size_t count, Result* out);

// True when the pattern matches at address. Check again just before every write: another mod
// may have changed the bytes since you resolved the address.
bool pattern_at(uintptr_t address, const char* pattern);
bool bytes_are(uintptr_t address, const void* expected, size_t len);

// The map's entries, for logging or a self-test.
size_t entry_count();
const char* entry_name(size_t index);
const char* entry_rule(size_t index);

// Address -> RVA in the bound module (0 if outside it).
uint32_t rva_of(uintptr_t address);

// ---- Reflection: the game's own registration tables, by name (works at DLL start) ----------

// A native class, by the name it registers (without the U/A prefix): "EndEquipWindow".
struct ClassSites {
    Status status = Status::NotFound;
    const char* detail = "";
    uintptr_t static_class_fn = 0;     // GetPrivateStaticClass (StaticClass)
    uintptr_t class_global = 0;        // the static UClass* it fills (G)
    uintptr_t class_load_site = 0;     // its `mov rax, [rip+G]`
    uintptr_t register_natives_fn = 0; // StaticRegisterNatives<Class>
    uintptr_t natives_table = 0;       // {const char* name, exec} pairs (0 if the class has none)
    uint32_t natives_count = 0;
    uintptr_t natives_lea_site = 0;    // the `lea` that loads the table (for a short table the
                                       // compiler unrolled, the `mov` of its first name)
    uintptr_t class_params = 0;        // UE4CodeGen_Private::FClassParams
    uintptr_t link_info = 0;           // {Z_Construct_UFunction, const char* name} pairs
    uint32_t link_count = 0;
    uintptr_t class_constructor = 0;   // InternalConstructor<Class>
    uintptr_t vtable = 0;              // the class's vtable, from its constructor
    explicit operator bool() const { return status == Status::Ok; }
};
ClassSites class_sites(const char* class_name);

struct NativeSite {
    Status status = Status::NotFound;
    const char* detail = "";
    uintptr_t pair = 0;      // the {name, exec} entry
    uintptr_t name = 0;      // the ASCII name it points at
    uintptr_t exec = 0;      // the exec thunk (UFunction::Func)
    explicit operator bool() const { return status == Status::Ok; }
};
NativeSite native(const ClassSites&, const char* function_name);

struct FunctionSite {
    Status status = Status::NotFound;
    const char* detail = "";
    uintptr_t link_entry = 0;       // the {constructor, name} entry in the class's link info
    uintptr_t constructor = 0;      // Z_Construct_UFunction_<Class>_<Name>
    uintptr_t cache_load_site = 0;  // the constructor's `mov rax, [rip+C]`
    uintptr_t cache_global = 0;     // C: the static UFunction* it fills
    uintptr_t params = 0;           // UE4CodeGen_Private::FFunctionParams
    uint32_t parms_size = 0;        // its ParmsSize (FFunctionParams::StructureSize)
    uint32_t function_flags = 0;
    explicit operator bool() const { return status == Status::Ok; }
};
FunctionSite function(const ClassSites&, const char* function_name);

// The natives table / link info run that holds every one of the given names (when you know
// members, not the class).
struct TableRun {
    Status status = Status::NotFound;
    const char* detail = "";
    uintptr_t base = 0;
    uint32_t count = 0;
    explicit operator bool() const { return status == Status::Ok; }
};
TableRun natives_with(const char* const* function_names, size_t n);
TableRun link_info_with(const char* const* function_names, size_t n);

// ---- Live objects (after the engine has started) -------------------------------------------
// Through ue.GUObjectArray and ue.FNamePool. Every pointer is checked before it is read; these
// return 0 / false on anything unexpected.

// The UClass named class_name ("EndEquipWindow", or a Blueprint class "Equip_C"), or 0. Names
// are compared in full, number suffix included ("Image_68"); a class's default object is not a
// class. The class found is remembered (and checked again on the next call).
uintptr_t live_find_class(const char* class_name);
// The UFunction function_name of that class, or 0. *func gets UFunction::Func when given.
uintptr_t live_find_function(const char* class_name, const char* function_name, uintptr_t* func = nullptr);
// The offset of a property (UPROPERTY) of a class, its super classes included, or -1. Works
// for native and Blueprint classes ("Equip_C") once the class is loaded.
int32_t live_property_offset(const char* class_name, const char* property_name);
// An FName's text, as UTF-8 (the pool keeps non-ASCII names as UTF-16). False if the index is
// not valid. This form gives the base name only; pass the FName's number too for the full name
// ("Image" and 69 give "Image_68"). Class, function and property names are compared as UTF-8.
bool live_name(uint32_t comparison_index, char* buffer, size_t size);
bool live_name(uint32_t comparison_index, uint32_t number, char* buffer, size_t size);
// Number of object slots in GUObjectArray (0 if unavailable).
int32_t live_object_count();
// Returns the next live object of the exact class, starting at cursor. An exact
// object name may be supplied to look up a class default object.
uintptr_t live_find_instance(const char* class_name, const char* object_name, int32_t& cursor);
bool live_object_valid(uintptr_t object);
// Enumerate live objects in array order or resolve an object index and optional serial.
void live_visit_objects(void (*visitor)(uintptr_t object, void* context), void* context);
uintptr_t live_object_by_index(int32_t index, int32_t serial = 0);

}  // namespace REBIRTH_ADDR_NAMESPACE
