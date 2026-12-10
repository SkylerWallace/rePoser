#include "NativeConsole.h"
#include "Unreal.h"
#include "../vendor/rebirth_addr/rebirth_addr.h"

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include <atomic>
#include <cstdint>
#include <cwchar>
#include <iterator>

namespace reposer {
namespace {

using Dispatch = bool(*)(const wchar_t*);
using Exec = bool(*)(void*, const wchar_t*, void*, void*);

std::atomic<Dispatch> commandHandler{};
std::atomic<Exec> originalExec{};

// After its last named built-in command, UGameViewportClient::Exec calls
// ProcessConsoleExec on the viewport itself. The subsequent GameInstance call
// has a different receiver load. Read the slot from the viewport call.
constexpr char viewportExecRule[] =
    "WPAUSERENDERCLOCK|R|F|J49 8D 4D C0 48 8B 01 45 33 C9 4C 8B C6 "
    "48 8B D7 FF 90 ?? ?? ?? ?? 84 C0";
constexpr std::size_t viewportDisplacement = 18;

// Verify the leaf ABI and its resolved target before keeping the original thunk.
constexpr char execThunkPattern[] =
    "B8 38 00 00 00 E8 ?? ?? ?? ?? 48 2B E0 C6 44 24 20 00 E8 ?? ?? ?? ?? 48 83 C4 38 C3";
constexpr std::size_t execForwardCallDisplacement = 19;

unreal::Address gameViewport() {
    const auto type = unreal::find("/Script/Engine.GameViewportClient");
    const auto engine = unreal::find("/Script/Engine.GameEngine");
    if (!type || !engine) return nullptr;

    unreal::Address result{};
    for (const auto instance : unreal::objects(engine)) {
        if (!unreal::valid(instance)) continue;
        const auto cls = unreal::type(instance);
        const auto field = unreal::findProperty(cls, "GameViewport");
        if (!field || field.kind() != "ObjectProperty" || field.dimension() != 1 ||
            field.size() != static_cast<int>(sizeof(unreal::Address))) continue;
        const auto offset = field.offset();
        if (offset < 0 || offset > unreal::structureSize(cls) - field.size()) continue;
        const auto viewport = unreal::read<unreal::Address>(instance, offset);
        if (!unreal::valid(viewport) || !unreal::isA(viewport, type)) continue;
        if (result && result != viewport) return nullptr;
        result = viewport;
    }
    return result;
}

bool dispatchConsole(void* object, const wchar_t* command, void* output, void* executor) {
    const auto original = originalExec.load();
    if (const auto dispatch = commandHandler.load(); dispatch && command) {
        const auto* text = command;
        while (*text == L' ' || *text == L'\t') ++text;
        constexpr wchar_t prefix[] = L"rfportrait_";
        if (std::wcsncmp(text, prefix, std::size(prefix) - 1) == 0 && unreal::canInvoke()) {
            try {
                if (dispatch(text)) return true;
            } catch (...) {
                // The engine still owns unhandled commands.
            }
        }
    }
    return original(object, command, output, executor);
}

}

bool installConsoleHandler(Dispatch dispatch) {
    if (!dispatch || !unreal::canInvoke()) return false;
    if (const auto installed = commandHandler.load()) return installed == dispatch;

    const auto thunk = rebirth_addr::resolve("ue.UObject.ProcessConsoleExec");
    const auto callee = rebirth_addr::resolve("ue.UObject.CallFunctionByNameWithArguments");
    const auto call = rebirth_addr::run_rule(viewportExecRule);
    if (!thunk || !callee || !call || !rebirth_addr::pattern_at(thunk.address, execThunkPattern)) return false;

    const auto displacement = thunk.address + execForwardCallDisplacement;
    const auto relative = unreal::read<std::int32_t>(reinterpret_cast<const std::byte*>(displacement));
    if (displacement + sizeof(relative) + relative != callee.address) return false;

    const auto slotOffset = unreal::read<std::int32_t>(
        reinterpret_cast<const std::byte*>(call.address), viewportDisplacement);
    if (slotOffset <= 0 || slotOffset % static_cast<int>(alignof(void*)) != 0) return false;
    const auto viewport = gameViewport();
    if (!viewport) return false;
    const auto table = unreal::read<unreal::Address>(viewport);
    if (!table || !rebirth_addr::rva_of(reinterpret_cast<std::uintptr_t>(table))) return false;
    const auto slot = table + slotOffset;
    if (reinterpret_cast<std::uintptr_t>(slot) % alignof(void*) != 0 ||
        !rebirth_addr::rva_of(reinterpret_cast<std::uintptr_t>(slot))) return false;

    MEMORY_BASIC_INFORMATION region{};
    if (!VirtualQuery(slot, &region, sizeof(region)) || region.State != MEM_COMMIT ||
        region.AllocationBase != GetModuleHandleW(nullptr) || region.Protect != PAGE_READONLY ||
        static_cast<std::size_t>(slot - static_cast<std::byte*>(region.BaseAddress)) > region.RegionSize - sizeof(void*) ||
        unreal::read<std::uintptr_t>(slot) != thunk.address) return false;

    // This slot remains live for the process lifetime.
    HMODULE self{};
    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
        reinterpret_cast<LPCWSTR>(&dispatchConsole), &self)) return false;

    DWORD protection{};
    if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &protection)) return false;
    originalExec.store(reinterpret_cast<Exec>(thunk.address));
    const auto pointer = reinterpret_cast<void* volatile*>(slot);
    const auto patch = reinterpret_cast<void*>(&dispatchConsole);
    const auto original = reinterpret_cast<void*>(thunk.address);
    const auto previous = InterlockedCompareExchangePointer(pointer, patch, original);
    DWORD ignored{};
    if (!VirtualProtect(slot, sizeof(void*), protection, &ignored)) {
        if (previous == original) InterlockedCompareExchangePointer(pointer, original, patch);
        VirtualProtect(slot, sizeof(void*), protection, &ignored);
        return false;
    }
    if (previous != original) return false;
    commandHandler.store(dispatch);
    return true;
}

}
