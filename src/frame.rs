use crate::{capture::portrait_crop, desktop};
use std::{
    io,
    path::PathBuf,
    ptr::null_mut,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT, RECT},
    Graphics::Gdi::{
        BLACK_BRUSH, BeginPaint, ClientToScreen, CombineRgn, CreateRectRgn, CreateSolidBrush,
        DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect,
        GetStockObject, InvalidateRect, PAINTSTRUCT, RGN_DIFF, SetBkMode, SetTextColor,
        SetWindowRgn, TRANSPARENT, UpdateWindow,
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
    Cover,
}

#[derive(Default)]
struct State {
    geometry: Option<String>,
    covered: bool,
    mode: Mode,
    progress: Option<Progress>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Progress {
    total: usize,
    finished: usize,
    failed: usize,
    started: Instant,
    estimated_end: Option<Instant>,
}

pub struct Frame {
    state: Arc<Mutex<State>>,
    stop: mpsc::Sender<()>,
}

impl Frame {
    pub fn new() -> io::Result<Self> {
        Self::for_game(None)
    }

    pub fn for_game(root: Option<PathBuf>) -> io::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let (stop, receiver) = mpsc::channel();
        let (started, ready) = mpsc::sync_channel(1);
        let shared = state.clone();
        std::thread::Builder::new()
            .name("studio-capture-guide".into())
            .spawn(move || {
                // The guide and its message loop stay on this thread.
                unsafe { run(shared, receiver, started, root) };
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

    pub fn cover(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        state.mode = Mode::Cover;
        if state.covered {
            state.geometry.clone()
        } else {
            None
        }
    }

    pub fn begin_progress(&self, total: usize) {
        self.state.lock().unwrap().progress = Some(Progress {
            total,
            finished: 0,
            failed: 0,
            started: Instant::now(),
            estimated_end: None,
        });
    }

    pub fn update_progress(&self, finished: usize, failed: usize) {
        if let Some(progress) = &mut self.state.lock().unwrap().progress {
            if progress.finished != finished && finished > 0 {
                let now = Instant::now();
                let seconds_per_model = (now - progress.started).as_secs_f64() / finished as f64;
                let remaining = progress.total.saturating_sub(finished);
                progress.estimated_end =
                    Some(now + Duration::from_secs_f64(seconds_per_model * remaining as f64));
            }
            progress.finished = finished;
            progress.failed = failed;
        }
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

fn format_time(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}

unsafe extern "system" fn draw_window(window: HWND, message: u32, w: usize, l: isize) -> isize {
    unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Mutex<State>;
        if message != WM_PAINT || state.is_null() {
            return DefWindowProcW(window, message, w, l);
        }
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        let mut bounds = RECT::default();
        GetClientRect(window, &mut bounds);
        FillRect(dc, &bounds, GetStockObject(BLACK_BRUSH).cast());
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00ffffff);
        let progress = (*state).lock().unwrap().progress;
        let center = bounds.bottom / 2;
        let draw_text = |text: &str, y: i32| {
            let text = desktop::wide(text);
            let mut row = RECT {
                top: y - 12,
                bottom: y + 12,
                ..bounds
            };
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut row,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        };
        if let Some(progress) = progress {
            draw_text("Generating assets…", center - 46);
            let generated = progress.finished.saturating_sub(progress.failed);
            let mut count = format!("{generated} of {} screenshots generated", progress.total);
            if progress.failed > 0 {
                count.push_str(&format!("  ·  {} failed", progress.failed));
            }
            draw_text(&count, center - 22);
            let width = (bounds.right * 3 / 4).min(420);
            let left = (bounds.right - width) / 2;
            let mut bar = RECT {
                left,
                right: left + width,
                top: center,
                bottom: center + 8,
            };
            let track = CreateSolidBrush(0x00333333);
            FillRect(dc, &bar, track);
            DeleteObject(track);
            bar.right = left + (width as usize * progress.finished / progress.total.max(1)) as i32;
            let fill = CreateSolidBrush(0x00ffbf00);
            FillRect(dc, &bar, fill);
            DeleteObject(fill);
            let now = Instant::now();
            let elapsed = format_time(now.saturating_duration_since(progress.started).as_secs());
            let eta = if progress.finished == progress.total {
                "0:00".into()
            } else if let Some(end) = progress.estimated_end {
                format_time(
                    end.saturating_duration_since(now)
                        .as_secs_f64()
                        .ceil()
                        .max(1.0) as u64,
                )
            } else {
                "Estimating…".into()
            };
            draw_text(&format!("Elapsed {elapsed}  ·  ETA {eta}"), center + 30);
        } else {
            draw_text("Generating assets…", center);
        }
        EndPaint(window, &paint);
        0
    }
}

unsafe fn run(
    state: Arc<Mutex<State>>,
    stop: mpsc::Receiver<()>,
    started: mpsc::SyncSender<io::Result<()>>,
    root: Option<PathBuf>,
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
            lpfnWndProc: Some(draw_window),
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
        let mut last_progress = None;
        loop {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let pids = match &root {
                Some(root) => desktop::game_pids_at(root),
                None => desktop::game_processes(false),
            }
            .unwrap_or_default();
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
                (Some((x, y, w, h)), Mode::Cover) => {
                    let current = (x, y, w, h, mode);
                    if previous != Some(current) {
                        if !guide.is_null() {
                            DestroyWindow(guide);
                        }
                        guide = CreateWindowExW(
                            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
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
                            null_mut(),
                        );
                        if !guide.is_null() {
                            SetWindowLongPtrW(guide, GWLP_USERDATA, Arc::as_ptr(&state) as isize);
                        }
                        if !guide.is_null()
                            && SetWindowPos(
                                guide,
                                HWND_TOPMOST,
                                x,
                                y,
                                w,
                                h,
                                SWP_NOACTIVATE | SWP_SHOWWINDOW,
                            ) != 0
                        {
                            UpdateWindow(guide);
                            previous = Some(current);
                        }
                    }
                    let progress = state.lock().unwrap().progress;
                    let stamp = progress.map(|p| (p, p.started.elapsed().as_secs()));
                    if !guide.is_null() && stamp != last_progress {
                        InvalidateRect(guide, std::ptr::null(), 0);
                        last_progress = stamp;
                    }
                }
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
            state.lock().unwrap().covered = mode == Mode::Cover
                && previous.is_some_and(|(_, _, _, _, shown)| shown == Mode::Cover);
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
