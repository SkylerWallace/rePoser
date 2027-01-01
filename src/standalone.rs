use crate::{
    bridge::{Bridge, STUDIO_PROBE},
    desktop,
    installation::BIN,
};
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
        CloseHandle, ERROR_BAD_LENGTH, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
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

const DLL_NAME: &str = "rePoserBridge.dll";
const RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rePoserBridge.dll"));
const SCRIPT: &[u8] = include_bytes!("../native/studio.lua");
const CUTSCENE_LEVELS: &[u8] = include_bytes!("../data/cutscene-levels.tsv");
const CUTSCENE_DEPENDENCIES: &[u8] = include_bytes!("../data/cutscene-dependencies.tsv");
const CUTSCENE_ATTACHMENTS: &[u8] = include_bytes!("../data/cutscene-attachments.tsv");
const CUTSCENE_FADES: &[u8] = include_bytes!("../data/cutscene-fades.tsv");
const CUTSCENE_MUSIC: &[u8] = include_bytes!("../data/cutscene-music.tsv");
const CUTSCENE_JUMPS: &[u8] = include_bytes!("../data/cutscene-jumps.tsv");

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
            let runtime = home.join("native-runtime").join(format!(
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
        Bridge::new(self.runtime.clone())
    }

    fn dll(&self) -> PathBuf {
        self.runtime.join(DLL_NAME)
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
    if session.runtime.join("bridge-ready").is_file() && loaded_runtime(&session)? {
        let bridge = session.bridge();
        write_launcher(bridge.folder())?;
        return Ok(Some(bridge));
    }
    Ok(None)
}

pub fn attach(home: &Path, root: &Path) -> io::Result<Bridge> {
    let session = Session::find(home, root, 0)?
        .ok_or_else(|| io::Error::other("Start Rebirth before attaching."))?;
    let _lock = AttachLock::acquire(session.pid)?;
    if !loaded_runtime(&session)? {
        let access = PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE
            | PROCESS_VM_READ;
        let writable = Session::find(home, root, access)?
            .ok_or_else(|| io::Error::other("Rebirth closed before attaching."))?;
        if writable.runtime != session.runtime {
            return Err(io::Error::other(
                "Rebirth restarted before rePoser could attach.",
            ));
        }
        stage_runtime(&session.runtime)?;
        load_module(&writable, loader_address(writable.pid)?, &writable.dll())?;
    }
    let bridge = session.bridge();
    write_launcher(bridge.folder())?;
    if !session.runtime.join("bridge-ready").is_file() {
        wait_for_bridge(&bridge, Duration::from_secs(30)).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!(
                    "{error} See {}.",
                    session.runtime.join("rePoser-native.log").display()
                ),
            )
        })?;
        fs::write(session.runtime.join("bridge-ready"), [])?;
    }
    Ok(bridge)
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
    let deadline = Instant::now() + timeout;
    let startup_error = || fs::read_to_string(bridge.folder().join("startup-error.txt")).ok();
    let id = loop {
        if let Some(error) = startup_error() {
            return Err(io::Error::other(error.trim().to_owned()));
        }
        // A previous attach can leave its read-only probe queued if rePoser exits.
        if let Some(id) = bridge.pending_studio_probe() {
            break id;
        }
        match bridge.send_with(STUDIO_PROBE, None, |_, _| Ok(String::new())) {
            Ok(id) => break id,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if Instant::now() >= deadline {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "The rePoser bridge still has another command waiting for Rebirth.",
                    ));
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(error),
        }
    };
    loop {
        if let Some(error) = startup_error() {
            bridge.withdraw(&id);
            return Err(io::Error::other(error.trim().to_owned()));
        }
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
    fs::create_dir_all(runtime)?;
    write_atomic(&runtime.join(DLL_NAME), RUNTIME)?;
    write_atomic(&runtime.join("studio.lua"), SCRIPT)?;
    write_atomic(&runtime.join("cutscene-levels.tsv"), CUTSCENE_LEVELS)?;
    write_atomic(
        &runtime.join("cutscene-dependencies.tsv"),
        CUTSCENE_DEPENDENCIES,
    )?;
    write_atomic(
        &runtime.join("cutscene-attachments.tsv"),
        CUTSCENE_ATTACHMENTS,
    )?;
    write_atomic(&runtime.join("cutscene-fades.tsv"), CUTSCENE_FADES)?;
    write_atomic(&runtime.join("cutscene-music.tsv"), CUTSCENE_MUSIC)?;
    write_atomic(&runtime.join("cutscene-jumps.tsv"), CUTSCENE_JUMPS)?;
    write_launcher(runtime)
}

struct Module {
    name: OsString,
    path: PathBuf,
    base: usize,
}

fn modules(pid: u32) -> io::Result<Vec<Module>> {
    // Windows can return ERROR_BAD_LENGTH while the process loads or unloads DLLs.
    let deadline = Instant::now() + Duration::from_secs(1);
    let snapshot = loop {
        match Handle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) }) {
            Ok(snapshot) => break snapshot,
            Err(error)
                if error.raw_os_error() == Some(ERROR_BAD_LENGTH as i32)
                    && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("Could not list loaded modules for Rebirth (PID {pid}): {error}"),
                ));
            }
        }
    };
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

fn loaded_runtime(session: &Session) -> io::Result<bool> {
    let Some(module) = modules(session.pid)?
        .into_iter()
        .find(|module| module.name.eq_ignore_ascii_case(DLL_NAME))
    else {
        return Ok(false);
    };
    if same_file(&module.path, &session.dll()) {
        return Ok(true);
    }
    Err(io::Error::other(
        "A different rePoser bridge is already loaded. Restart Rebirth to use this copy.",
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
                    "Windows did not finish loading the rePoser bridge. Restart Rebirth before trying again.",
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
    fn every_catalog_scene_has_one_valid_staging_plan() {
        use std::collections::BTreeSet;
        let mut groups = BTreeSet::new();
        let mut events = BTreeSet::new();
        let mut maps = BTreeSet::new();
        for row in std::str::from_utf8(CUTSCENE_LEVELS)
            .unwrap()
            .lines()
            .skip(1)
        {
            let fields: Vec<_> = row.split('\t').collect();
            if let Some(group) = fields[0].strip_prefix('@') {
                assert_eq!(fields.len(), 2);
                assert!(groups.insert(group));
                assert!(!fields[1].is_empty());
                maps.extend(fields[1].split(','));
            } else if fields[0].starts_with('/') {
                assert_eq!(fields.len(), 2);
                assert!(fields[0].starts_with("/Game/Level/Game/Field/"), "{row}");
                assert!(fields[1].split(',').all(|map| maps.contains(map)), "{row}");
            } else {
                assert_eq!(fields.len(), 5);
                assert!(events.insert(fields[0]));
                assert!(groups.contains(fields[3]), "{row}");
                assert!(fields.iter().all(|field| !field.is_empty()));
                maps.extend(fields[4].split(','));
            }
        }
        let catalog = include_str!("../data/scene-details.tsv")
            .lines()
            .skip(1)
            .map(|line| line.split_once('\t').unwrap().0)
            .collect::<BTreeSet<_>>();
        assert_eq!(events, catalog);
        let mut dependencies = BTreeSet::new();
        for row in std::str::from_utf8(CUTSCENE_DEPENDENCIES)
            .unwrap()
            .lines()
            .skip(1)
        {
            let fields: Vec<_> = row.split('\t').collect();
            assert_eq!(fields.len(), 3);
            assert!(
                events.contains(fields[0]) && dependencies.insert(fields[0]),
                "{row}"
            );
            match fields[1] {
                "supplement" => assert_eq!(fields[2], "-"),
                "interior" | "ambient" | "arena" | "overlay" => {
                    assert!(
                        fields[2]
                            .split(',')
                            .all(|path| path.starts_with("/Game/Level/Game/Field/"))
                    );
                    if fields[1] != "overlay" {
                        assert!(fields[2].contains("_Terrain") && fields[2].contains("_Light"));
                    }
                }
                _ => panic!("Unknown dependency mode in {row}"),
            }
        }
    }

    #[test]
    fn attach_recovers_a_queued_probe_and_preserves_other_commands() {
        let temp = tempfile::tempdir().unwrap();
        let bridge = Bridge::new(temp.path().to_owned());
        bridge.send(STUDIO_PROBE).unwrap();
        let error = wait_for_bridge(&bridge, Duration::ZERO).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        let command = temp.path().join("portrait-command.txt");
        assert!(!command.exists());

        let id = bridge.send("close").unwrap();
        let error = wait_for_bridge(&bridge, Duration::ZERO).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(
            fs::read_to_string(command).unwrap(),
            format!("rfportrait_studio {id} close")
        );
    }

    #[test]
    fn stages_the_native_bridge_and_studio_script() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("running game");
        stage_runtime(&runtime).unwrap();
        stage_runtime(&runtime).unwrap();
        assert!(fs::read(runtime.join(DLL_NAME)).unwrap().starts_with(b"MZ"));
        assert_eq!(fs::read(runtime.join("studio.lua")).unwrap(), SCRIPT);
        assert_eq!(
            fs::read(runtime.join("cutscene-levels.tsv")).unwrap(),
            CUTSCENE_LEVELS
        );
        assert_eq!(
            fs::read(runtime.join("cutscene-dependencies.tsv")).unwrap(),
            CUTSCENE_DEPENDENCIES
        );
        assert_eq!(
            fs::read(runtime.join("cutscene-attachments.tsv")).unwrap(),
            CUTSCENE_ATTACHMENTS
        );
        assert_eq!(
            fs::read(runtime.join("cutscene-music.tsv")).unwrap(),
            CUTSCENE_MUSIC
        );
        assert_eq!(
            fs::read(runtime.join("cutscene-fades.tsv")).unwrap(),
            CUTSCENE_FADES
        );
        assert_eq!(
            fs::read(runtime.join("cutscene-jumps.tsv")).unwrap(),
            CUTSCENE_JUMPS
        );
        assert!(Bridge::new(runtime).installed());
    }
}
