#![windows_subsystem = "windows"]

mod archives;
mod blender;
mod blender_assets;
mod bridge;
mod camera_keys;
mod capture;
mod desktop;
mod frame;
mod installation;
mod layout;
mod lighting;
mod outfits;
mod path_input;
mod portrait_bank;
mod portrait_demo;
mod portrait_template;
mod pose_editor;
mod pose_menu;
mod scene_timing;
mod settings;
mod setup;
mod standalone;
mod updates;
mod uuu_pose;
mod workflow;

use bridge::StudioInstance;
use layout::LayoutMessage;
use std::{env, path::PathBuf};
use workflow::{Action, JobResult, Studio};

const APP_NAME: &str = "rePoser";
const STUDIO_WIDTH: f32 = 720.;
const MIN_WINDOW_WIDTH: f32 = 360.;
const STUDIO_THEME: iced::Theme = iced::Theme::Dark;

fn main() {
    let mut args = env::args_os().skip(1);
    let command = args.next();
    let command = command.as_deref().and_then(|value| value.to_str());
    if command == Some("--portrait-template-worker") {
        let paths: Vec<_> = args.map(PathBuf::from).collect();
        if let Err(error) = portrait_bank::run(&paths) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if command == Some("--portrait-template-test") {
        let paths: Vec<_> = args.map(PathBuf::from).collect();
        if let Err(error) = portrait_template::run(&paths) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if matches!(command, Some("--portrait-demo" | "--portrait-demo-replay")) {
        let args: Vec<_> = args.map(PathBuf::from).collect();
        let result = if command == Some("--portrait-demo-replay") {
            portrait_demo::replay(&args)
        } else {
            portrait_demo::run(&args)
        };
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    if matches!(
        command,
        Some("--read-scene-timing" | "--extract-scene" | "--list-model-packages")
    ) {
        use std::path::Path;
        let values: Vec<_> = args.collect();
        let result: Result<String, Box<dyn std::error::Error>> = match (command, values.as_slice())
        {
            (Some("--read-scene-timing"), [root, child, character]) => scene_timing::read(
                Path::new(root),
                Path::new(child),
                &character.to_string_lossy(),
            )
            .map_err(Into::into),
            (Some("--extract-scene"), [archive, scene, output]) => archives::extract_scene(
                Path::new(archive),
                &scene.to_string_lossy(),
                Path::new(output),
            ),
            (Some("--list-model-packages"), [archive]) => archives::list_models(Path::new(archive)),
            _ => Err("Invalid archive or timing command arguments".into()),
        };
        match result {
            Ok(output) => print!("{output}"),
            Err(error) => {
                eprintln!("{error:#}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(error) = run() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};

        let message: Vec<_> = error.to_string().encode_utf16().chain([0]).collect();
        let title: Vec<_> = APP_NAME.encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_ICONERROR,
            )
        };
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let game = match env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
        [] => None,
        [flag, path] if flag == "--game-root" => Some(PathBuf::from(path)),
        _ => return Err("Usage: rePoser [--game-root PATH]".into()),
    };
    let _instance = match StudioInstance::acquire() {
        Ok(instance) => instance,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let title = desktop::wide(APP_NAME);
            unsafe {
                let window = FindWindowW(std::ptr::null(), title.as_ptr());
                if !window.is_null() {
                    if IsIconic(window) != 0 {
                        ShowWindow(window, SW_RESTORE);
                    }
                    SetForegroundWindow(window);
                }
            }
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    let resources = setup::prepare_resources()?;
    let icon = image::load_from_memory(include_bytes!("../assets/rePoser.png"))?.into_rgba8();
    let (icon_width, icon_height) = icon.dimensions();
    let icon = iced::window::icon::from_rgba(icon.into_raw(), icon_width, icon_height)?;
    let (preferences, settings_error) = match settings::Preferences::load() {
        Ok(preferences) => (preferences, None),
        Err(error) => (
            settings::Preferences::default(),
            Some(format!("Could not read settings. {error}")),
        ),
    };
    let handoff = updates::Handoff::default();
    let update_handoff = handoff.clone();
    let startup_width = preferences.startup_width as f32;
    let level = preferences.level();
    iced::application(
        move || {
            setup::App::boot(
                resources.clone(),
                game.clone(),
                preferences.clone(),
                settings_error.clone(),
                update_handoff.clone(),
            )
        },
        setup::App::update,
        setup::App::view,
    )
    .title(APP_NAME)
    .theme(STUDIO_THEME)
    .font(include_bytes!("../assets/CascadiaMono-Regular.ttf").as_slice())
    .window(iced::window::Settings {
        size: iced::Size::new(startup_width, 980.),
        level,
        min_size: Some(iced::Size::new(MIN_WINDOW_WIDTH, 520.)),
        icon: Some(icon),
        exit_on_close_request: false,
        ..Default::default()
    })
    .subscription(setup::App::subscription)
    .run()?;
    let pending = handoff.lock().unwrap().take();
    if let Some(update) = pending {
        let exe = env::current_exe()?;
        let backup = updates::install(&update.prepared, &exe).map_err(|error| {
            std::io::Error::other(format!("Could not install rePoser update. {error}"))
        })?;
        drop(_instance);
        if update.restart {
            updates::restart(&exe, &backup)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum Message {
    Setup(setup::SetupMessage),
    Settings(settings::Change),
    Update(updates::Message),
    StudioTask(u64, Box<Message>),
    Layout(LayoutMessage),
    SaveWorkspace,
    Mesh(String),
    Action(Action),
    PoseMenu(pose_menu::Message),
    Job(JobResult),
    Seek(u32),
    SeekDone,
    ToggleStudioPause,
    CloseWindow(iced::window::Id),
    Tick,
    AnimationFrame(iced::time::Instant),
    CameraInput(camera_keys::Input),
    CameraTick,
}

fn valid_object(path: &str) -> bool {
    path.starts_with('/')
        && path.rsplit_once('.').is_some_and(|(package, name)| {
            package.len() > 1
                && !name.is_empty()
                && package
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        })
}
