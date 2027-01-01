use std::{
    ffi::OsStr,
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW},
    System::Threading::CreateMutexW,
};

pub(crate) const STUDIO_PROBE: &str = "catalog @studio";

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

pub struct StudioInstance(HANDLE);

impl StudioInstance {
    pub fn acquire() -> io::Result<Self> {
        let name = wide(OsStr::new(r"Local\RetroFitsCharacterPoseStudio.Instance"));
        // Keep the same named object alive as the PowerShell editor.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let code = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let instance = Self(handle);
        if code == ERROR_ALREADY_EXISTS {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Close the other rePoser window first.",
            ));
        }
        Ok(instance)
    }
}

impl Drop for StudioInstance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub struct Lease {
    id: String,
    path: PathBuf,
    stop: mpsc::Sender<()>,
}

impl Lease {
    pub fn start(folder: &Path) -> io::Result<Self> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?;
        let id = format!("{}{}", time.as_nanos(), std::process::id());
        let path = folder.join(format!("portrait-studio-owner-{id}.txt"));
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .write_all(b"1")?;

        let (stop, receiver) = mpsc::channel();
        let heartbeat = path.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("studio-heartbeat".into())
            .spawn(move || {
                let mut count = 1_u64;
                while matches!(
                    receiver.recv_timeout(Duration::from_secs(1)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    count = count.wrapping_add(1);
                    // Updating an existing file cannot recreate a lease that Rebirth has retired.
                    match fs::OpenOptions::new()
                        .write(true)
                        .truncate(true)
                        .open(&heartbeat)
                    {
                        Ok(mut file) => {
                            let _ = write!(file, "{count}");
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                        Err(_) => {}
                    }
                }
                let _ = fs::remove_file(heartbeat);
            })
        {
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok(Self { id, path, stop })
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug, Clone)]
pub struct Bridge(PathBuf);

impl Bridge {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub fn installed(&self) -> bool {
        self.0.join("studio.lua").is_file()
    }

    #[cfg(test)]
    pub fn send(&self, action: &str) -> io::Result<String> {
        self.send_with(action, None, |_, _| Ok(String::new()))
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    pub fn send_with(
        &self,
        action: &str,
        owner: Option<&Lease>,
        stage: impl FnOnce(&Path, &str) -> io::Result<String>,
    ) -> io::Result<String> {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos()
            .to_string();
        let suffix = stage(&self.0, &id)?;
        let owner = owner
            .map(|lease| format!(" owner:{}", lease.id))
            .unwrap_or_default();
        let result = self.publish(
            "portrait-command.txt",
            &id,
            &format!("rfportrait_studio {id} {action}{suffix}{owner}"),
            false,
        );
        if result.is_err() {
            self.cleanup_stage(&id);
        }
        result?;
        Ok(id)
    }

    pub fn seek(&self, session: &str, milliseconds: u32) -> io::Result<()> {
        let seconds = milliseconds / 1000;
        let fraction = milliseconds % 1000;
        self.publish(
            "portrait-studio-seek.tsv",
            session,
            &format!("{session}\t{seconds}.{fraction:03}"),
            true,
        )
    }

    pub fn withdraw(&self, id: &str) {
        let path = self.0.join("portrait-command.txt");
        if fs::read_to_string(&path)
            .is_ok_and(|contents| contents.starts_with(&format!("rfportrait_studio {id} ")))
        {
            if fs::remove_file(path).is_ok() {
                self.cleanup_stage(id);
            }
        }
    }

    pub(crate) fn pending_studio_probe(&self) -> Option<String> {
        let command = fs::read_to_string(self.0.join("portrait-command.txt")).ok()?;
        let (id, action) = command
            .strip_prefix("rfportrait_studio ")?
            .split_once(' ')?;
        (action == STUDIO_PROBE && id.parse::<u128>().is_ok()).then(|| id.to_owned())
    }

    fn cleanup_stage(&self, id: &str) {
        for name in [
            format!("studio-scene-{id}.tsv"),
            format!("studio-pose-{id}.tsv"),
            format!("studio-pose-{id}.tsv.metadata.tsv"),
            format!("studio-thumbnail-{id}.png"),
        ] {
            let _ = fs::remove_file(self.0.join(name));
        }
    }

    pub fn reply(&self, id: &str) -> Option<Result<String, String>> {
        parse_reply(
            &fs::read_to_string(self.0.join("portrait-studio-reply.tsv")).ok()?,
            id,
        )
    }

    fn publish(&self, name: &str, id: &str, data: &str, replace: bool) -> io::Result<()> {
        let staged = self.0.join(format!("{name}.{id}.tmp"));
        if let Err(error) = fs::write(&staged, data) {
            let _ = fs::remove_file(&staged);
            return Err(error);
        }
        let from = wide(staged.as_os_str());
        let to = wide(self.0.join(name).as_os_str());
        let flags = if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 {
            let error = io::Error::last_os_error();
            let _ = fs::remove_file(&staged);
            return Err(error);
        }
        Ok(())
    }
}

fn parse_reply(text: &str, id: &str) -> Option<Result<String, String>> {
    let mut lines = text.lines();
    let (reply_id, status) = lines.next()?.split_once('\t')?;
    if reply_id != id || lines.next_back()? != format!("{id}\tend") {
        return None;
    }
    let detail = lines.collect::<Vec<_>>().join("\n");
    match status {
        "ok" => Some(Ok(detail)),
        "error" => Some(Err(without_script_path(&detail).to_owned())),
        _ => None,
    }
}

/// Lua starts its messages with where they came from ("...\studio.lua:12: ").
fn without_script_path(message: &str) -> &str {
    message
        .split_once("studio.lua:")
        .and_then(|(_, rest)| rest.split_once(": "))
        .filter(|(line, _)| !line.is_empty() && line.bytes().all(|byte| byte.is_ascii_digit()))
        .map_or(message, |(_, text)| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_commands_carry_a_heartbeat_and_drop_releases_it() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pose-studio-lease-{nonce}"));
        fs::create_dir(&dir).unwrap();
        let bridge = Bridge(dir.clone());
        let lease = Lease::start(&dir).unwrap();
        let id = bridge
            .send_with("outfit /Game/Mesh.Mesh", Some(&lease), |_, _| {
                Ok(String::new())
            })
            .unwrap();
        let command = fs::read_to_string(dir.join("portrait-command.txt")).unwrap();
        assert_eq!(
            command,
            format!(
                "rfportrait_studio {id} outfit /Game/Mesh.Mesh owner:{}",
                lease.id
            )
        );
        assert!(lease.exists());
        let path = lease.path.clone();
        drop(lease);
        assert!(!path.exists());
        bridge.withdraw(&id);
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn command_is_exclusive_and_seek_replaces_the_previous_sample() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pose-studio-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let bridge = Bridge(dir.clone());

        let id = bridge.send("load /Game/Tifa.Tifa /Game/Idle.Idle").unwrap();
        assert!(bridge.send("close").is_err());
        let command = dir.join("portrait-command.txt");
        assert_eq!(
            fs::read_to_string(&command).unwrap(),
            format!("rfportrait_studio {id} load /Game/Tifa.Tifa /Game/Idle.Idle")
        );
        bridge.withdraw("0");
        assert!(command.exists());
        bridge.withdraw(&id);
        assert!(!command.exists());

        bridge.seek(&id, 100).unwrap();
        bridge.seek(&id, 1500).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("portrait-studio-seek.tsv")).unwrap(),
            format!("{id}\t1.500")
        );
        fs::remove_file(dir.join("portrait-studio-seek.tsv")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn ignores_partial_and_stale_replies() {
        assert_eq!(parse_reply("42\tok\n0.000000\t1.250000\n", "42"), None);
        let complete = "42\tok\n0.000000\t1.250000\n42\tend\n";
        assert_eq!(parse_reply(complete, "41"), None);
        assert_eq!(
            parse_reply(complete, "42"),
            Some(Ok("0.000000\t1.250000".into()))
        );
        assert_eq!(
            parse_reply("42\terror\nWrong skeleton\n42\tend\n", "42"),
            Some(Err("Wrong skeleton".into()))
        );
    }

    #[test]
    fn errors_drop_the_script_path() {
        assert_eq!(
            without_script_path(r"...eStudio\native-runtime\4-01dd\studio.lua:6265: No race: wait."),
            "No race: wait."
        );
        assert_eq!(
            without_script_path("Could not read studio.lua: denied"),
            "Could not read studio.lua: denied"
        );
    }
}
