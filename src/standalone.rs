use crate::{bridge::Bridge, desktop, installation::BIN};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0,
        WAIT_TIMEOUT,
    },
    System::{
        Diagnostics::{
            Debug::WriteProcessMemory,
            ToolHelp::{
                CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW,
                TH32CS_SNAPMODULE,
            },
        },
        LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            GetModuleFileNameW, GetModuleHandleExW, GetModuleHandleW, GetProcAddress,
        },
        Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
        },
        Threading::{
            CreateMutexW, CreateRemoteThread, GetProcessTimes, OpenProcess, PROCESS_CREATE_THREAD,
            PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
            PROCESS_VM_READ, PROCESS_VM_WRITE, QueryFullProcessImageNameW, ReleaseMutex,
            WaitForSingleObject,
        },
    },
};

const BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/reposer-ue4ss.zip"));
const SCRIPT: &[u8] = include_bytes!("../RetroFitsPortraitPose/Scripts/main.lua");
const SCRIPTS: &str = "Mods/RetroFitsPortraitPose/Scripts";

pub fn available() -> bool {
    !BUNDLE.is_empty()
}

struct Handle(HANDLE);

impl Handle {
    fn new(raw: HANDLE) -> io::Result<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct AttachLock(Handle);

impl AttachLock {
    fn acquire(pid: u32) -> io::Result<Self> {
        let name = desktop::wide(format!(r"Local\rePoser-Attach-{pid}"));
        let mutex = Handle::new(unsafe { CreateMutexW(null(), 0, name.as_ptr()) })?;
        match unsafe { WaitForSingleObject(mutex.0, 0) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(mutex)),
            WAIT_TIMEOUT => Err(io::Error::other(
                "Another rePoser window is attaching to Rebirth.",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for AttachLock {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.0) };
    }
}

struct Session {
    process: Handle,
    pid: u32,
    runtime: PathBuf,
}

impl Session {
    fn find(home: &Path, root: &Path, access: u32) -> io::Result<Option<Self>> {
        let executable = root.join(BIN).join("ff7rebirth_.exe").canonicalize()?;
        for pid in desktop::game_processes(false)? {
            let Ok(process) =
                Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
            else {
                continue;
            };
            if !same_file(&image_path(process.0)?, &executable) {
                continue;
            }
            let process = Handle::new(unsafe {
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | access, 0, pid)
            })?;
            if !same_file(&image_path(process.0)?, &executable) {
                continue;
            }
            let mut created = unsafe { std::mem::zeroed::<FILETIME>() };
            let mut exited = created;
            let mut kernel = created;
            let mut user = created;
            if unsafe {
                GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user)
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let runtime = home.join("runtime").join(format!(
                "{pid}-{:08x}{:08x}",
                created.dwHighDateTime, created.dwLowDateTime
            ));
            return Ok(Some(Self {
                process,
                pid,
                runtime,
            }));
        }
        Ok(None)
    }

    fn bridge(&self) -> Bridge {
        Bridge::new(self.runtime.join(SCRIPTS))
    }

    fn dll(&self) -> PathBuf {
        self.runtime.join("UE4SS.dll")
    }

    fn retrofits_runtime(&self, module: &Path) -> Option<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA")?;
        let runtime = PathBuf::from(local)
            .join("retroFITS/Portraits/runtime")
            .join(self.runtime.file_name()?);
        same_file(module, &runtime.join("UE4SS.dll")).then_some(runtime)
    }
}

fn image_path(process: HANDLE) -> io::Result<PathBuf> {
    let mut path = vec![0; 32768];
    let mut size = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..size as usize])))
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left
            .to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy()),
        _ => false,
    }
}

pub fn connected(home: &Path, root: &Path) -> io::Result<Option<Bridge>> {
    let Some(session) = Session::find(home, root, 0)? else {
        return Ok(None);
    };
    if let Some(module) = ue4ss_module(session.pid)?
        && let Some(runtime) = session.retrofits_runtime(&module.path)
    {
        let bridge = Bridge::new(runtime.join(SCRIPTS));
        if runtime.join("bridge-ready").is_file() && bridge.installed() {
            write_launcher(bridge.folder())?;
            return Ok(Some(bridge));
        }
        return Ok(None);
    }
    if !session.runtime.join("bridge-ready").is_file() {
        return Ok(None);
    }
    Ok(loaded_runtime(&session)?.then(|| session.bridge()))
}

pub fn wait_for_existing_loader(home: &Path, root: &Path, deadline: Instant) -> io::Result<()> {
    loop {
        let session = Session::find(home, root, 0)?
            .ok_or_else(|| io::Error::other("Rebirth closed before UE4SS started."))?;
        if ue4ss_module(session.pid)?.is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The existing UE4SS loader did not start in Rebirth.",
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }
}

pub fn attach(home: &Path, root: &Path) -> io::Result<Bridge> {
    let session = Session::find(home, root, 0)?
        .ok_or_else(|| io::Error::other("Start Rebirth and load a save before attaching."))?;
    let _lock = AttachLock::acquire(session.pid)?;
    if let Some(module) = ue4ss_module(session.pid)? {
        if let Some(runtime) = session.retrofits_runtime(&module.path) {
            let bridge = Bridge::new(runtime.join(SCRIPTS));
            wait_for_bridge(&bridge, Duration::from_secs(30))?;
            write_launcher(bridge.folder())?;
            return Ok(bridge);
        }
        if !same_file(&module.path, &session.dll()) {
            let folder = shared_bridge_folder(home, root)?;
            let bridge = Bridge::new(folder);
            if !bridge.installed() {
                return Err(io::Error::other(
                    "Rebirth is already running UE4SS. Choose Add bridge to existing UE4SS, then restart Rebirth.",
                ));
            }
            write_launcher(bridge.folder())?;
            wait_for_bridge(&bridge, Duration::from_secs(60)).map_err(|error| {
                if error.kind() == io::ErrorKind::TimedOut {
                    io::Error::other("The installed UE4SS has not started the rePoser bridge. Restart Rebirth and check that RetroFitsPortraitPose is enabled.")
                } else { error }
            })?;
            return Ok(bridge);
        }
    } else {
        if !available() {
            return Err(io::Error::other("This build has no bundled UE4SS runtime."));
        }
        if session.runtime.exists() {
            return Err(io::Error::other(
                "UE4SS could not finish attaching in this session. Restart Rebirth before trying again.",
            ));
        }
        let access = PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE
            | PROCESS_VM_READ;
        let writable = Session::find(home, root, access)?
            .ok_or_else(|| io::Error::other("Rebirth closed before attaching."))?;
        if writable.runtime != session.runtime {
            return Err(io::Error::other(
                "Rebirth restarted. Attach again once a save is loaded.",
            ));
        }
        stage_runtime(&session.runtime)?;
        load_runtime(&writable)?;
    }
    let bridge = session.bridge();
    if !session.runtime.join("bridge-ready").is_file() {
        wait_for_bridge(&bridge, Duration::from_secs(30)).map_err(|error| {
            io::Error::other(format!(
                "{error} See {}.",
                session.runtime.join("UE4SS.log").display()
            ))
        })?;
        fs::write(session.runtime.join("bridge-ready"), [])?;
    }
    Ok(bridge)
}

pub fn existing_mods(home: &Path, root: &Path) -> io::Result<Option<PathBuf>> {
    if let Some(session) = Session::find(home, root, 0)?
        && let Some(module) = ue4ss_module(session.pid)?
    {
        if same_file(&module.path, &session.dll())
            || session.retrofits_runtime(&module.path).is_some()
        {
            return Ok(None);
        }
        return Ok(module.path.parent().map(mods_path));
    }
    let bin = root.join(BIN);
    Ok([bin.join("ue4ss"), bin]
        .into_iter()
        .find(|folder| folder.join("UE4SS.dll").is_file())
        .map(|folder| mods_path(&folder)))
}

pub fn blender_mapping_path(home: &Path, root: &Path) -> io::Result<PathBuf> {
    let session = Session::find(home, root, 0)?
        .ok_or_else(|| io::Error::other("Rebirth is no longer running."))?;
    let module = ue4ss_module(session.pid)?
        .ok_or_else(|| io::Error::other("The UE4SS runtime is unavailable."))?;
    module
        .path
        .parent()
        .map(|runtime| runtime.join("Mappings.usmap"))
        .ok_or_else(|| io::Error::other("Could not locate the UE4SS runtime folder."))
}

fn mods_path(runtime: &Path) -> PathBuf {
    // Older Rebirth builds accept a single ModsFolderPath override.
    if let Ok(settings) = fs::read_to_string(runtime.join("UE4SS-settings.ini")) {
        for line in settings.lines() {
            if let Some((name, value)) = line.split_once('=')
                && name.trim().eq_ignore_ascii_case("ModsFolderPath")
            {
                let value = value
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"');
                if !value.is_empty() {
                    return runtime.join(value);
                }
            }
        }
    }
    runtime.join("Mods")
}

fn shared_bridge_folder(home: &Path, root: &Path) -> io::Result<PathBuf> {
    // Keep separate installations from consuming one another's requests.
    let canonical = root.canonicalize()?.to_string_lossy().to_lowercase();
    let key = canonical.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    Ok(home
        .join("existing-ue4ss")
        .join(format!("{key:016x}"))
        .join("Scripts"))
}

fn bootstrap(folder: &Path) -> String {
    use std::fmt::Write;
    let path = folder.join("main.lua");
    let mut script = String::from("-- rePoser bridge loader\nassert(loadfile(\"");
    for &byte in path.to_string_lossy().as_bytes() {
        write!(script, "\\{byte:03}").unwrap();
    }
    script.push_str("\"))()\n");
    script
}

pub fn has_existing_bridge(home: &Path, root: &Path) -> io::Result<bool> {
    let Some(mods) = existing_mods(home, root)? else {
        return Ok(false);
    };
    let folder = shared_bridge_folder(home, root)?;
    Ok(
        fs::read(folder.join("main.lua")).as_deref().ok() == Some(SCRIPT)
            && fs::read(mods.join("RetroFitsPortraitPose/Scripts/main.lua"))
                .as_deref()
                .ok()
                == Some(bootstrap(&folder).as_bytes()),
    )
}

pub fn install_existing_bridge_at(home: &Path, root: &Path, mods: &Path) -> io::Result<()> {
    let folder = shared_bridge_folder(home, root)?;
    fs::create_dir_all(&folder)?;
    write_atomic(&folder.join("main.lua"), SCRIPT)?;
    write_launcher(&folder)?;

    let scripts = mods.join("RetroFitsPortraitPose/Scripts");
    let target = scripts.join("main.lua");
    let loader = bootstrap(&folder);
    fs::create_dir_all(&scripts)?;
    match fs::read(&target) {
        Ok(previous) if previous == loader.as_bytes() => {}
        Ok(previous) => {
            if !previous.starts_with(b"-- rePoser bridge loader\n") {
                let mut backup = tempfile::Builder::new()
                    .prefix("previous-bridge-")
                    .suffix(".lua")
                    .tempfile_in(&folder)?;
                std::io::Write::write_all(&mut backup, &previous)?;
                backup.keep().map_err(|error| error.error)?;
            }
            write_atomic(&target, loader.as_bytes())?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            write_atomic(&target, loader.as_bytes())?
        }
        Err(error) => return Err(error),
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(scripts.parent().unwrap().join("enabled.txt"))?;
    Ok(())
}

fn write_launcher(folder: &Path) -> io::Result<()> {
    let launcher = format!("{}\n", std::env::current_exe()?.display());
    write_atomic(
        &folder.join("portrait-studio-native-launcher.txt"),
        launcher.as_bytes(),
    )
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if fs::read(path).as_deref().ok() == Some(bytes) {
        return Ok(());
    }
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    staged.write_all(bytes)?;
    staged.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn wait_for_bridge(bridge: &Bridge, timeout: Duration) -> io::Result<()> {
    let id = bridge.send_with("catalog @studio", None, |_, _| Ok(String::new()))?;
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(reply) = bridge.reply(&id) {
            return reply.map(|_| ()).map_err(io::Error::other);
        }
        if Instant::now() >= deadline {
            bridge.withdraw(&id);
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The rePoser bridge did not answer.",
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn stage_runtime(runtime: &Path) -> io::Result<()> {
    let parent = runtime.parent().unwrap();
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let mut bundle = zip::ZipArchive::new(io::Cursor::new(BUNDLE))?;
    bundle.extract(staging.path())?;
    for required in [
        "UE4SS.dll",
        "UE4SS-settings.ini",
        "Mods/shared/UEHelpers/UEHelpers.lua",
    ] {
        if !staging.path().join(required).is_file() {
            return Err(io::Error::other(format!(
                "The bundled UE4SS runtime is missing {required}."
            )));
        }
    }
    let scripts = staging.path().join(SCRIPTS);
    fs::create_dir_all(&scripts)?;
    fs::write(scripts.join("main.lua"), SCRIPT)?;
    write_launcher(&scripts)?;
    let mods = if staging
        .path()
        .join("Mods/UE4SS1005Fix/dlls/main.dll")
        .is_file()
    {
        "UE4SS1005Fix : 1\nRetroFitsPortraitPose : 1\n"
    } else {
        "RetroFitsPortraitPose : 1\n"
    };
    fs::write(staging.path().join("Mods/mods.txt"), mods)?;
    fs::rename(staging.path(), runtime)
}

struct Module {
    name: OsString,
    path: PathBuf,
    base: usize,
}

fn modules(pid: u32) -> io::Result<Vec<Module>> {
    let snapshot = Handle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) })?;
    let mut entry = MODULEENTRY32W {
        dwSize: size_of::<MODULEENTRY32W>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { Module32FirstW(snapshot.0, &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut modules = Vec::new();
    loop {
        let read =
            |data: &[u16]| OsString::from_wide(data.split(|&value| value == 0).next().unwrap());
        modules.push(Module {
            name: read(&entry.szModule),
            path: PathBuf::from(read(&entry.szExePath)),
            base: entry.modBaseAddr as usize,
        });
        if unsafe { Module32NextW(snapshot.0, &mut entry) } == 0 {
            return Ok(modules);
        }
    }
}

fn ue4ss_module(pid: u32) -> io::Result<Option<Module>> {
    Ok(modules(pid)?
        .into_iter()
        .find(|module| module.name.eq_ignore_ascii_case("UE4SS.dll")))
}

fn loaded_runtime(session: &Session) -> io::Result<bool> {
    let Some(module) = ue4ss_module(session.pid)? else {
        return Ok(false);
    };
    if same_file(&module.path, &session.dll()) {
        return Ok(true);
    }
    Err(io::Error::other(
        "This Rebirth session already has another UE4SS loader. Start Rebirth with that loader disabled, then attach again.",
    ))
}

fn loader_address(pid: u32) -> io::Result<usize> {
    let kernel = desktop::wide("kernel32.dll");
    let mut owner = null_mut();
    let mut path = vec![0u16; 32768];
    let (address, length) = unsafe {
        let kernel = GetModuleHandleW(kernel.as_ptr());
        let address = GetProcAddress(kernel, c"LoadLibraryW".as_ptr().cast())
            .ok_or_else(io::Error::last_os_error)? as usize;
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut owner,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        (
            address,
            GetModuleFileNameW(owner, path.as_mut_ptr(), path.len() as u32),
        )
    };
    if length == 0 || length as usize >= path.len() {
        return Err(io::Error::last_os_error());
    }
    // A forwarded export can belong to KernelBase instead of Kernel32.
    let path = PathBuf::from(OsString::from_wide(&path[..length as usize]));
    let remote = modules(pid)?
        .into_iter()
        .find(|module| same_file(&module.path, &path))
        .ok_or_else(|| io::Error::other("Rebirth's Windows DLL loader could not be located."))?;
    Ok(remote.base + (address - owner as usize))
}

fn load_runtime(session: &Session) -> io::Result<()> {
    let address = loader_address(session.pid)?;
    for name in ["msvcp140_atomic_wait.dll", "msvcp140_codecvt_ids.dll"] {
        if !modules(session.pid)?
            .iter()
            .any(|module| module.name.eq_ignore_ascii_case(name))
        {
            let dll = session.runtime.join("VC143").join(name);
            if dll.is_file() {
                load_module(session, address, &dll)?;
            }
        }
    }
    load_module(session, address, &session.dll())?;
    if !loaded_runtime(session)? {
        return Err(io::Error::other(
            "Rebirth could not load the bundled UE4SS DLL.",
        ));
    }
    Ok(())
}

fn load_module(session: &Session, address: usize, path: &Path) -> io::Result<()> {
    let dll = desktop::wide(path.as_os_str());
    let bytes = size_of_val(dll.as_slice());
    let process = session.process.0;
    let remote = unsafe {
        VirtualAllocEx(
            process,
            null(),
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    if remote.is_null() {
        return Err(io::Error::last_os_error());
    }
    let result = (|| {
        if unsafe { WriteProcessMemory(process, remote, dll.as_ptr().cast(), bytes, null_mut()) }
            == 0
        {
            return Err(io::Error::last_os_error());
        }
        // The address is the target process's LoadLibraryW. The only argument is our bundled DLL path.
        let start = unsafe {
            std::mem::transmute::<usize, unsafe extern "system" fn(*mut std::ffi::c_void) -> u32>(
                address,
            )
        };
        Handle::new(unsafe {
            CreateRemoteThread(process, null(), 0, Some(start), remote, 0, null_mut())
        })
    })();
    match result {
        Ok(thread) => {
            if unsafe { WaitForSingleObject(thread.0, 30_000) } != WAIT_OBJECT_0 {
                // The target may still be reading the buffer. Keep it until the game exits.
                return Err(io::Error::other(
                    "Windows did not finish loading UE4SS. Restart Rebirth before trying again.",
                ));
            }
            unsafe { VirtualFreeEx(process, remote, 0, MEM_RELEASE) };
            if !modules(session.pid)?
                .iter()
                .any(|module| same_file(&module.path, path))
            {
                return Err(io::Error::other(format!(
                    "Rebirth could not load {}.",
                    path.display()
                )));
            }
            Ok(())
        }
        Err(error) => {
            unsafe { VirtualFreeEx(process, remote, 0, MEM_RELEASE) };
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_ue4ss_bridge_preserves_loader_and_stages_payload_in_app_data() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("app data");
        let game = temp.path().join("Rebirth");
        let runtime = game.join(BIN).join("ue4ss");
        let mods = runtime.join("custom mods");
        let scripts = mods.join("RetroFitsPortraitPose/Scripts");
        fs::create_dir_all(&scripts).unwrap();
        fs::write(game.join(BIN).join("ff7rebirth_.exe"), []).unwrap();
        fs::write(runtime.join("UE4SS.dll"), "existing loader").unwrap();
        fs::write(
            runtime.join("UE4SS-settings.ini"),
            "ModsFolderPath = custom mods\n",
        )
        .unwrap();
        fs::write(mods.join("mods.txt"), "OtherMod : 1\n").unwrap();
        fs::write(scripts.join("main.lua"), "previous rePoser").unwrap();

        assert!(!has_existing_bridge(&home, &game).unwrap());
        install_existing_bridge_at(&home, &game, &mods).unwrap();
        install_existing_bridge_at(&home, &game, &mods).unwrap();
        assert!(has_existing_bridge(&home, &game).unwrap());
        let folder = shared_bridge_folder(&home, &game).unwrap();
        assert_eq!(fs::read(folder.join("main.lua")).unwrap(), SCRIPT);
        fs::write(folder.join("main.lua"), "outdated payload").unwrap();
        assert!(!has_existing_bridge(&home, &game).unwrap());
        install_existing_bridge_at(&home, &game, &mods).unwrap();
        assert!(has_existing_bridge(&home, &game).unwrap());
        assert_eq!(
            fs::read_to_string(scripts.join("main.lua")).unwrap(),
            bootstrap(&folder)
        );
        assert!(scripts.parent().unwrap().join("enabled.txt").is_file());
        let backups: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("previous-bridge-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).unwrap(),
            "previous rePoser"
        );
        assert_eq!(
            fs::read_to_string(runtime.join("UE4SS.dll")).unwrap(),
            "existing loader"
        );
        assert_eq!(
            fs::read_to_string(mods.join("mods.txt")).unwrap(),
            "OtherMod : 1\n"
        );
        assert!(!scripts.join("portrait-studio-native-launcher.txt").exists());
    }
}
