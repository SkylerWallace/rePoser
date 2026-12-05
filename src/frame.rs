use crate::{capture::portrait_crop, desktop};
use std::{
    io,
    ptr::null_mut,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::Gdi::{
        ClientToScreen, CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, RGN_DIFF,
        SetWindowRgn,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Off,
    Portrait,
    Full,
}

#[derive(Default)]
struct State {
    geometry: Option<String>,
    mode: Mode,
}

pub struct Frame {
    state: Arc<Mutex<State>>,
    stop: mpsc::Sender<()>,
}

impl Frame {
    pub fn new() -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let (stop, receiver) = mpsc::channel();
        let (started, ready) = mpsc::sync_channel(1);
        let shared = state.clone();
        std::thread::Builder::new()
            .name("studio-capture-guide".into())
            .spawn(move || {
                // The guide and its message loop stay on this thread.
                unsafe { run(shared, receiver, started) };
            })?;
        ready.recv().map_err(io::Error::other)??;
        Ok(Self { state, stop })
    }

    pub fn mode(&self, mode: &str) {
        self.state.lock().unwrap().mode = match mode {
            "portrait" => Mode::Portrait,
            "full" => Mode::Full,
            _ => Mode::Off,
        };
    }

    pub fn geometry(&self) -> Option<String> {
        self.state.lock().unwrap().geometry.clone()
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

unsafe extern "system" fn find_window(window: HWND, param: LPARAM) -> i32 {
    unsafe {
        let search = &mut *(param as *mut Search<'_>);
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if search.pids.contains(&pid)
            && IsWindowVisible(window) != 0
            && GetWindow(window, GW_OWNER).is_null()
        {
            search.window = window;
            0
        } else {
            1
        }
    }
}

struct Search<'a> {
    pids: &'a [u32],
    window: HWND,
}

unsafe fn run(
    state: Arc<Mutex<State>>,
    stop: mpsc::Receiver<()>,
    started: mpsc::SyncSender<io::Result<()>>,
) {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(std::ptr::null());
        let class_name = desktop::wide(format!(
            "RebirthStudioCaptureGuide{:?}",
            GetCurrentThreadId()
        ));
        let brush = CreateSolidBrush(0x00ffbf00);
        let class = WNDCLASSW {
            hInstance: module,
            hbrBackground: brush,
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            let _ = started.send(Err(io::Error::last_os_error()));
            DeleteObject(brush);
            return;
        }
        let _ = started.send(Ok(()));
        let mut guide: HWND = null_mut();
        let mut owner = null_mut();
        let mut previous = None;
        loop {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let pids = desktop::game_processes(false).unwrap_or_default();
            let mut search = Search {
                pids: &pids,
                window: null_mut(),
            };
            EnumWindows(
                Some(find_window),
                (&mut search as *mut Search<'_>) as LPARAM,
            );
            let game = search.window;
            let mut rect = RECT::default();
            let mut origin = POINT::default();
            let bounds = (!game.is_null()
                && IsIconic(game) == 0
                && GetClientRect(game, &mut rect) != 0
                && ClientToScreen(game, &mut origin) != 0
                && rect.right > 0
                && rect.bottom > 0)
                .then(|| (origin.x, origin.y, rect.right, rect.bottom));
            let mode = {
                let mut state = state.lock().unwrap();
                state.geometry = bounds.map(|(_, _, w, h)| {
                    let (left, top, side) = portrait_crop(w as u32, h as u32);
                    format!("{w},{h},{left},{top},{side}")
                });
                state.mode
            };
            if owner != game || (!guide.is_null() && IsWindow(guide) == 0) {
                if !guide.is_null() {
                    DestroyWindow(guide);
                }
                guide = null_mut();
                owner = game;
                previous = None;
            }
            match (bounds, mode) {
                (Some((x, y, w, h)), Mode::Portrait | Mode::Full) => {
                    if guide.is_null() {
                        guide = CreateWindowExW(
                            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                            class_name.as_ptr(),
                            std::ptr::null(),
                            WS_POPUP,
                            x,
                            y,
                            w,
                            h,
                            game,
                            null_mut(),
                            module,
                            std::ptr::null(),
                        );
                        if !guide.is_null() {
                            SetLayeredWindowAttributes(guide, 0, 235, LWA_ALPHA);
                        }
                    }
                    let current = (x, y, w, h, mode);
                    if !guide.is_null() && previous != Some(current) {
                        let (left, top, right, bottom) = if mode == Mode::Portrait {
                            let (left, top, side) = portrait_crop(w as u32, h as u32);
                            (
                                left as i32,
                                top as i32,
                                (left + side) as i32,
                                (top + side) as i32,
                            )
                        } else {
                            (0, 0, w, h)
                        };
                        let region = CreateRectRgn(left, top, right, bottom);
                        if right - left > 4 && bottom - top > 4 {
                            let inside = CreateRectRgn(left + 2, top + 2, right - 2, bottom - 2);
                            CombineRgn(region, region, inside, RGN_DIFF);
                            DeleteObject(inside);
                        }
                        if SetWindowRgn(guide, region, 1) == 0 {
                            DeleteObject(region);
                        }
                        if SetWindowPos(
                            guide,
                            null_mut(),
                            x,
                            y,
                            w,
                            h,
                            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                        ) != 0
                        {
                            previous = Some(current);
                        }
                    }
                }
                _ => {
                    if !guide.is_null() {
                        ShowWindow(guide, SW_HIDE);
                    }
                    previous = None;
                }
            }
            if !matches!(
                stop.recv_timeout(Duration::from_millis(160)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
        if !guide.is_null() {
            DestroyWindow(guide);
        }
        UnregisterClassW(class_name.as_ptr(), module);
        DeleteObject(brush);
    }
}

use windows_sys::Win32::System::Threading::GetCurrentThreadId;
