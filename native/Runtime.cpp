#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#include "LuaReflection.h"
#include "Mapping.h"
#include "NativeConsole.h"
#include "lauxlib.h"
#include "lualib.h"
#include "rebirth_addr.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <map>
#include <stdexcept>
#include <string>
#include <vector>

namespace reposer {
namespace {

using Clock = std::chrono::steady_clock;
using Milliseconds = std::chrono::milliseconds;
using unreal::Address;

HMODULE runtimeModule;
std::filesystem::path runtimeFolder;
lua_State* studio;
HHOOK startupHook;
UINT startupMessage;
HWND gameWindow;
bool pumping;
std::atomic<bool> ready;
std::atomic<bool> commandPending;
int commandCallback = LUA_NOREF;
int consoleCallback = LUA_NOREF;
Address frameFunction;
Address frameActor;
unreal::NativeFunction originalFrameCallback;
int frameCallback = LUA_NOREF;

struct Task {
    int function;
    Milliseconds interval;
    bool repeat;
};

struct Hotkey {
    int key;
    int function;
    bool pending;
};

std::multimap<Clock::time_point, Task> tasks;
std::vector<Hotkey> hotkeys;

void log(std::string_view message) {
    std::ofstream(runtimeFolder / "rePoser-native.log", std::ios::app | std::ios::binary) << message << '\n';
}

void startupError(std::string_view message) {
    log(message);
    std::ofstream(runtimeFolder / "startup-error.txt", std::ios::binary) << message << '\n';
}

std::string error(lua_State* lua) {
    const char* message = lua_tostring(lua, -1);
    std::string result = message ? message : "Lua execution failed";
    lua_pop(lua, 1);
    return result;
}

int remember(lua_State* lua, int index) {
    luaL_checktype(lua, index, LUA_TFUNCTION);
    lua_pushvalue(lua, index);
    return luaL_ref(lua, LUA_REGISTRYINDEX);
}

int print(lua_State* lua) {
    const auto count = lua_gettop(lua);
    std::string message;
    for (int index = 1; index <= count; ++index) {
        std::size_t size{};
        const auto value = luaL_tolstring(lua, index, &size);
        if (index > 1) message += '\t';
        message.append(value, size);
        lua_pop(lua, 1);
    }
    if (!message.empty() && message.back() == '\n') message.pop_back();
    log(message);
    return 0;
}

int runOnGameThread(lua_State* lua) {
    luaL_checktype(lua, 1, LUA_TFUNCTION);
    lua_settop(lua, 1);
    lua_call(lua, 0, 0);
    return 0;
}

template<bool repeat>
int schedule(lua_State* lua) {
    const auto duration = luaL_checkinteger(lua, 1);
    if (duration < 0 || duration > 86'400'000) return luaL_error(lua, "Invalid Studio timer interval");
    const auto delay = Milliseconds(duration);
    tasks.emplace(Clock::now() + delay, Task{remember(lua, 2), delay, repeat});
    return 0;
}

int registerHotkey(lua_State* lua) {
    const auto key = luaL_checkinteger(lua, 1);
    if (key < VK_F1 || key > VK_F24) return luaL_error(lua, "Invalid Studio hotkey");
    hotkeys.push_back({static_cast<int>(key), remember(lua, 2), false});
    return 0;
}

int launchStudio(lua_State* lua) {
    try {
        std::ifstream file(runtimeFolder / "portrait-studio-native-launcher.txt");
        std::string path;
        if (!std::getline(file, path)) throw std::runtime_error("Open rePoser once to register the Studio launcher");
        const auto executable = std::filesystem::path(unreal::widen(path));
        if (!executable.is_absolute() || _wcsicmp(executable.extension().c_str(), L".exe") != 0 ||
            !std::filesystem::is_regular_file(executable)) {
            throw std::runtime_error("The registered rePoser executable is unavailable");
        }
        STARTUPINFOW startup{};
        startup.cb = sizeof(startup);
        PROCESS_INFORMATION child{};
        if (!CreateProcessW(executable.c_str(), nullptr, nullptr, nullptr, FALSE, 0, nullptr,
                            executable.parent_path().c_str(), &startup, &child)) {
            throw std::runtime_error("Windows could not launch the registered rePoser executable");
        }
        CloseHandle(child.hThread);
        CloseHandle(child.hProcess);
        return 0;
    } catch (const std::exception& failure) {
        return luaL_error(lua, "%s", failure.what());
    }
}

int registerMailbox(lua_State* lua) {
    luaL_unref(lua, LUA_REGISTRYINDEX, commandCallback);
    commandCallback = remember(lua, 1);
    return 0;
}

int registerConsole(lua_State* lua) {
    luaL_unref(lua, LUA_REGISTRYINDEX, consoleCallback);
    consoleCallback = remember(lua, 1);
    return 0;
}

bool dispatchConsole(const wchar_t* command) {
    if (!studio || consoleCallback == LUA_NOREF || !unreal::canInvoke()) return false;
    const auto input = unreal::narrow(command);
    lua_rawgeti(studio, LUA_REGISTRYINDEX, consoleCallback);
    lua_pushlstring(studio, input.data(), input.size());
    if (lua_pcall(studio, 1, 1, 0) != LUA_OK) {
        log(error(studio));
        return false;
    }
    const auto handled = lua_toboolean(studio, -1) != 0;
    lua_pop(studio, 1);
    return handled;
}

void afterPhysics(Address actor, void* frame, void* result) {
    originalFrameCallback(actor, frame, result);
    if (actor != frameActor || frameCallback == LUA_NOREF || !unreal::canInvoke()) return;
    const auto top = lua_gettop(studio);
    lua_rawgeti(studio, LUA_REGISTRYINDEX, frameCallback);
    pushObject(studio, actor);
    if (lua_pcall(studio, 1, 0, 0) != LUA_OK) log(error(studio));
    lua_settop(studio, top);
}

int registerAfterPhysics(lua_State* lua) {
    luaL_checktype(lua, 2, LUA_TFUNCTION);
    try {
        const auto actor = checkedObject(lua, 1);
        if (!actor) return luaL_error(lua, "Expected a preview actor for the frame callback");
        if (!frameFunction) {
            frameFunction = reinterpret_cast<Address>(rebirth_addr::live_find_function("Actor", "ForceNetUpdate"));
            originalFrameCallback = unreal::setNativeCallback(frameFunction, afterPhysics);
        }
        luaL_unref(lua, LUA_REGISTRYINDEX, frameCallback);
        frameActor = actor;
        frameCallback = remember(lua, 2);
        return 0;
    } catch (const std::exception& failure) {
        return luaL_error(lua, "%s", failure.what());
    }
}

int clearAfterPhysics(lua_State* lua) {
    luaL_unref(lua, LUA_REGISTRYINDEX, frameCallback);
    frameCallback = LUA_NOREF;
    frameActor = nullptr;
    if (frameFunction && originalFrameCallback) {
        unreal::restoreNativeCallback(frameFunction, afterPhysics, originalFrameCallback);
    }
    frameFunction = nullptr;
    return 0;
}

int generateMappings(lua_State* lua) {
    try {
        const auto output = runtimeFolder / "Mappings.usmap";
        writeMapping(output);
        log("Wrote CUE4Parse type mappings from Unreal reflection");
        return 0;
    } catch (const std::exception& failure) {
        return luaL_error(lua, "%s", failure.what());
    }
}

bool runTask(int function) {
    lua_rawgeti(studio, LUA_REGISTRYINDEX, function);
    if (lua_pcall(studio, 0, 1, 0) != LUA_OK) {
        log(error(studio));
        return true;
    }
    const auto stop = lua_toboolean(studio, -1) != 0;
    lua_pop(studio, 1);
    return stop;
}

LRESULT CALLBACK queueHotkey(int code, WPARAM key, LPARAM flags) {
    constexpr auto previousOrReleased = std::uintptr_t{3} << 30;
    if (code == HC_ACTION && (static_cast<std::uintptr_t>(flags) & previousOrReleased) == 0 &&
        (GetKeyState(VK_CONTROL) & 0x8000) && (GetKeyState(VK_MENU) & 0x8000)) {
        for (auto& hotkey : hotkeys) {
            if (static_cast<WPARAM>(hotkey.key) == key) hotkey.pending = true;
        }
    }
    return CallNextHookEx(nullptr, code, key, flags);
}

void pump() {
    if (commandPending.exchange(false) && commandCallback != LUA_NOREF) runTask(commandCallback);
    const auto deadline = Clock::now();
    for (auto next = tasks.begin(); next != tasks.end() && next->first <= deadline; next = tasks.begin()) {
        const auto task = next->second;
        tasks.erase(next);
        const auto stop = runTask(task.function);
        if (task.repeat && !stop) tasks.emplace(Clock::now() + (std::max)(Milliseconds(1), task.interval), task);
        else luaL_unref(studio, LUA_REGISTRYINDEX, task.function);
    }
    for (auto& hotkey : hotkeys) {
        if (hotkey.pending) {
            hotkey.pending = false;
            runTask(hotkey.function);
        }
    }
}

void CALLBACK windowTimer(HWND, UINT, UINT_PTR, DWORD) {
    if (!studio || pumping || !unreal::canInvoke()) return;
    pumping = true;
    try { pump(); }
    catch (const std::exception& failure) { log(failure.what()); }
    pumping = false;
}

void startStudio() {
    if (!unreal::canInvoke()) throw std::runtime_error("Rebirth is not ready to initialize the rePoser script");
    const auto path = runtimeFolder / "studio.lua";
    std::ifstream stream(path, std::ios::binary);
    if (!stream) throw std::runtime_error("The bundled Studio script is missing");
    const std::string source{std::istreambuf_iterator<char>(stream), std::istreambuf_iterator<char>()};
    const auto pathName = "@" + unreal::narrow(path.native());
    auto state = luaL_newstate();
    if (!state) throw std::runtime_error("Could not create the Studio script runtime");
    luaL_openlibs(state);
    registerReflection(state);
    lua_register(state, "print", print);
    lua_register(state, "RunOnGameThread", runOnGameThread);
    lua_register(state, "Delay", schedule<false>);
    lua_register(state, "Repeat", schedule<true>);
    lua_register(state, "BindStudioHotkey", registerHotkey);
    lua_register(state, "LaunchStudio", launchStudio);
    lua_register(state, "RegisterAfterPhysics", registerAfterPhysics);
    lua_register(state, "ClearAfterPhysics", clearAfterPhysics);
    lua_register(state, "RegisterMailbox", registerMailbox);
    lua_register(state, "RegisterStudioConsole", registerConsole);
    lua_register(state, "GenerateMappings", generateMappings);
    if (luaL_loadbufferx(state, source.data(), source.size(), pathName.c_str(), "t") != LUA_OK ||
        lua_pcall(state, 0, 0, 0) != LUA_OK) {
        const auto detail = error(state);
        lua_close(state);
        throw std::runtime_error(detail);
    }
    studio = state;
    const auto keyboard = SetWindowsHookExW(WH_KEYBOARD, queueHotkey, nullptr, GetCurrentThreadId());
    if (!keyboard || !SetTimer(gameWindow, reinterpret_cast<UINT_PTR>(&studio), 10, windowTimer)) {
        const auto code = GetLastError();
        if (keyboard) UnhookWindowsHookEx(keyboard);
        studio = nullptr;
        lua_close(state);
        const auto task = keyboard ? "Studio timer" : "Studio hotkey";
        throw std::runtime_error(std::string("Could not register the ") + task + " (Win32 " + std::to_string(code) + ")");
    }
    if (installConsoleHandler(dispatchConsole)) log("Studio commands are available through the Rebirth console");
    else log("Studio console commands are available through the local command file");
    log("Studio bridge ready on the verified Rebirth game thread");
    ready.store(true);
}

LRESULT CALLBACK startup(int code, WPARAM action, LPARAM payload) {
    if (code == HC_ACTION) {
        const auto message = reinterpret_cast<const CWPSTRUCT*>(payload);
        if (message->hwnd == gameWindow && message->message == startupMessage && !studio && unreal::canInvoke()) {
            try { startStudio(); }
            catch (const std::exception& failure) { startupError(failure.what()); }
        }
    }
    return CallNextHookEx(nullptr, code, action, payload);
}

BOOL CALLBACK findGameWindow(HWND window, LPARAM) {
    if (!IsWindowVisible(window) || GetWindow(window, GW_OWNER)) return TRUE;
    gameWindow = window;
    return FALSE;
}

[[noreturn]] void watchMailbox() {
    const auto mailbox = runtimeFolder / "portrait-command.txt";
    const auto directory = FindFirstChangeNotificationW(runtimeFolder.c_str(), FALSE, FILE_NOTIFY_CHANGE_FILE_NAME);
    if (directory == INVALID_HANDLE_VALUE) throw std::runtime_error("Could not monitor the Studio command directory");
    for (;;) {
        if (GetFileAttributesW(mailbox.c_str()) != INVALID_FILE_ATTRIBUTES) commandPending.store(true);
        // A rename can notify the watcher before the new file is readable.
        // Retry outstanding commands even if no more directory changes arrive.
        const auto result = WaitForSingleObject(directory, 500);
        if (result == WAIT_TIMEOUT) continue;
        if (result != WAIT_OBJECT_0 || !FindNextChangeNotification(directory)) break;
    }
    FindCloseChangeNotification(directory);
    throw std::runtime_error("The Studio command directory watcher stopped");
}

DWORD WINAPI initialize(void*) {
    try {
        std::vector<wchar_t> module(32768);
        const auto size = GetModuleFileNameW(runtimeModule, module.data(), static_cast<DWORD>(module.size()));
        if (!size || size >= module.size()) return 1;
        runtimeFolder = std::filesystem::path(std::wstring_view(module.data(), size)).parent_path();
        log("Resolving Rebirth native bindings");
        unreal::resolve();
        startupMessage = RegisterWindowMessageW(L"rePoser.Native.StartStudio");
        if (!startupMessage) throw std::runtime_error("Could not register the Studio startup message");
        const auto thread = unreal::gameThread();
        if (!thread) throw std::runtime_error("Rebirth has not initialized its game thread");
        EnumThreadWindows(thread, findGameWindow, 0);
        if (!gameWindow) throw std::runtime_error("The verified Rebirth game thread has no visible window");
        DWORD owner = 0;
        if (GetWindowThreadProcessId(gameWindow, &owner) != thread || owner != GetCurrentProcessId()) {
            throw std::runtime_error("The Rebirth window no longer belongs to this game's UI thread");
        }
        // Both callbacks already live in this process. Keep them thread-local
        // without registering a new per-session module path with Windows.
        startupHook = SetWindowsHookExW(WH_CALLWNDPROC, startup, nullptr, thread);
        if (!startupHook) {
            const auto code = GetLastError();
            throw std::runtime_error("Could not install the Studio startup callback (Win32 " + std::to_string(code) + ")");
        }
        const auto deadline = Clock::now() + std::chrono::seconds(12);
        do {
            DWORD_PTR result{};
            SendMessageTimeoutW(gameWindow, startupMessage, 0, 0, SMTO_ABORTIFHUNG | SMTO_BLOCK, 500, &result);
            if (ready.load() || std::filesystem::exists(runtimeFolder / "startup-error.txt")) break;
            Sleep(50);
        } while (Clock::now() < deadline);
        UnhookWindowsHookEx(startupHook);
        startupHook = nullptr;
        if (!ready.load()) {
            if (!std::filesystem::exists(runtimeFolder / "startup-error.txt")) {
                throw std::runtime_error("Rebirth did not dispatch the Studio startup callback");
            }
            return 1;
        }
        watchMailbox();
    } catch (const std::exception& failure) {
        startupError(failure.what());
        return 1;
    }
}

}
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, void*) {
    if (reason == DLL_PROCESS_ATTACH) {
        reposer::runtimeModule = instance;
        const auto thread = CreateThread(nullptr, 0, reposer::initialize, nullptr, 0, nullptr);
        if (!thread) return FALSE;
        CloseHandle(thread);
    }
    return TRUE;
}
