use super::installation;
use super::{
    Message, Studio,
    desktop::{self, Desktop},
};
use iced::{
    Element, Fill, Subscription, Task,
    widget::{column, container, row, scrollable, text},
};
use sk_iced::{
    components::{Appearance, ButtonTone, Panel, UiContext},
    motion::Policy,
    palette,
};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy)]
pub(super) enum Job {
    Initial,
    Browse,
    SetPath,
    Connect,
    AutoAttach,
}

#[derive(Debug, Clone)]
pub(super) enum SetupMessage {
    Run(Job),
    EditPath(String),
    PollGame,
    Done(Job, Result<Detected, String>),
}

#[derive(Debug, Clone, Default)]
pub(super) struct Detected {
    game: Option<PathBuf>,
    active: bool,
    bridge: Option<crate::bridge::Bridge>,
    existing_ue4ss: bool,
    bridge_added: bool,
}

impl Detected {
    fn needs_bridge(&self) -> bool {
        self.existing_ue4ss && !self.bridge_added
    }

    fn ready(&self) -> bool {
        self.active && self.bridge.is_some()
    }
}

pub(super) struct App {
    studio: Option<Box<Studio>>,
    studio_generation: u64,
    setup: Setup,
}

impl App {
    pub fn boot(resources: PathBuf, game: Option<PathBuf>) -> (Self, Task<Message>) {
        let mut setup = Setup {
            resources,
            explicit_game: game,
            path_draft: None,
            detected: Detected::default(),
            working: false,
            auto_attach_attempted: false,
            notice: String::new(),
        };
        let task = setup.start(Job::Initial);
        (
            Self {
                studio: None,
                studio_generation: 0,
                setup,
            },
            task,
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        if let Some(studio) = &self.studio {
            studio.view()
        } else {
            self.setup.view()
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.studio.is_some() {
            if matches!(
                message,
                Message::Setup(SetupMessage::PollGame) | Message::CloseWindow(_)
            ) && self.setup.refresh_active() == Some(false)
            {
                let closing = self.studio.take().unwrap().finish_after_game_exit();
                let window = match message {
                    Message::CloseWindow(id) => Some(id),
                    _ => closing,
                };
                return window.map_or_else(Task::none, iced::window::close);
            }
            let message = match message {
                Message::StudioTask(generation, message)
                    if generation == self.studio_generation =>
                {
                    *message
                }
                Message::StudioTask(_, _) | Message::Setup(SetupMessage::PollGame) => {
                    return Task::none();
                }
                message => message,
            };
            let task = self.studio.as_mut().unwrap().update(message);
            return self.scope_studio_task(task);
        }
        match message {
            Message::CloseWindow(id) if !self.setup.working => iced::window::close(id),
            Message::Setup(message) => {
                let task = self.setup.update(message);
                if !self.setup.working && self.setup.detected.ready() {
                    self.enter()
                } else {
                    task
                }
            }
            _ => Task::none(),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let current = self.studio.as_ref().map_or_else(
            || iced::window::close_requests().map(Message::CloseWindow),
            |studio| studio.subscription(),
        );
        if self.setup.detected.game.is_some() && !self.setup.working {
            Subscription::batch([
                current,
                iced::time::every(std::time::Duration::from_millis(500))
                    .map(|_| Message::Setup(SetupMessage::PollGame)),
            ])
        } else {
            current
        }
    }

    fn scope_studio_task(&self, task: Task<Message>) -> Task<Message> {
        let generation = self.studio_generation;
        task.map(move |message| Message::StudioTask(generation, Box::new(message)))
    }

    fn enter(&mut self) -> Task<Message> {
        let report = &self.setup.detected;
        let Some(game) = report.game.clone() else {
            return Task::none();
        };
        let timing_cache = std::env::var_os("REBIRTH_TIMING_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let development_cache = Path::new(env!("CARGO_MANIFEST_DIR")).join("scene-timing");
                if development_cache.is_dir() {
                    development_cache
                } else {
                    self.setup.resources.with_file_name("scene-timing")
                }
            });
        let desktop = Desktop { game, timing_cache };
        let bridge = report.bridge.clone().unwrap();
        let (studio, task) = Studio::boot(desktop, bridge);
        self.studio_generation += 1;
        self.studio = Some(Box::new(studio));
        self.scope_studio_task(task)
    }
}

struct Setup {
    resources: PathBuf,
    explicit_game: Option<PathBuf>,
    path_draft: Option<String>,
    detected: Detected,
    working: bool,
    auto_attach_attempted: bool,
    notice: String,
}

impl Setup {
    fn start(&mut self, job: Job) -> Task<Message> {
        self.working = true;
        self.notice = match job {
            Job::Connect if self.detected.needs_bridge() => {
                "Installing the bridge, starting Rebirth, and connecting…"
            }
            Job::Connect | Job::AutoAttach => "Connecting to Rebirth…",
            Job::Browse => "Waiting for game folder selection…",
            Job::SetPath => "Checking the game directory…",
            _ => "Looking for Rebirth…",
        }
        .into();
        let home = self.resources.parent().unwrap().to_path_buf();
        let path_draft = self.path_draft.clone();
        let preferred = if matches!(job, Job::AutoAttach) {
            self.detected.game.clone()
        } else {
            self.explicit_game.clone()
        };
        desktop::worker(
            move || {
                let result = (|| -> io::Result<Detected> {
                    let game = if matches!(job, Job::SetPath) {
                        let entered = path_draft.as_deref().unwrap_or("").trim();
                        let path = PathBuf::from(entered);
                        installation::save_game_root(&home, &path)?;
                        Some(path)
                    } else {
                        installation::detect(
                            &home,
                            preferred.as_deref(),
                            matches!(job, Job::Browse),
                        )?
                    };
                    let mut report = Detected {
                        game,
                        ..Detected::default()
                    };
                    if let Some(game) = &report.game {
                        if matches!(job, Job::Connect) {
                            report.bridge = Some(installation::connect(&home, game)?);
                        } else if matches!(job, Job::AutoAttach) {
                            report.bridge = Some(installation::attach_running(&home, game)?);
                        } else if desktop::game_active_at(game)? {
                            report.bridge = crate::standalone::connected(&home, game)?;
                        }
                        report.active = desktop::game_active_at(game)?;
                        report.existing_ue4ss =
                            crate::standalone::existing_mods(&home, game)?.is_some();
                        report.bridge_added = crate::standalone::has_existing_bridge(&home, game)?;
                    }
                    Ok(report)
                })();
                (job, result.map_err(|error| error.to_string()))
            },
            |(job, result)| Message::Setup(SetupMessage::Done(job, result)),
        )
    }

    fn update(&mut self, message: SetupMessage) -> Task<Message> {
        match message {
            SetupMessage::Done(job, result) => {
                self.working = false;
                self.notice.clear();
                match result {
                    Ok(report) => {
                        self.detected = report;
                        if matches!(job, Job::Browse | Job::SetPath) {
                            self.explicit_game = self.detected.game.clone();
                            self.auto_attach_attempted = false;
                            self.path_draft = None;
                        }
                    }
                    Err(error) => self.notice = error,
                }
            }
            _ if self.working => {}
            SetupMessage::Run(job) => {
                if matches!(job, Job::Connect) {
                    self.auto_attach_attempted = true;
                }
                return self.start(job);
            }
            SetupMessage::EditPath(value) => {
                self.path_draft = Some(value.replace('/', "\\"));
            }
            SetupMessage::PollGame => {
                self.refresh_active();
            }
        }
        if !self.working
            && self.detected.active
            && self.detected.bridge.is_none()
            && self.path_draft.is_none()
            && !self.auto_attach_attempted
            && !self.detected.needs_bridge()
            && (crate::standalone::available() || self.detected.existing_ue4ss)
        {
            self.auto_attach_attempted = true;
            return self.start(Job::AutoAttach);
        }
        Task::none()
    }

    fn refresh_active(&mut self) -> Option<bool> {
        let active = desktop::game_active_at(self.detected.game.as_deref()?).ok()?;
        self.detected.active = active;
        if !active {
            self.detected.bridge = None;
            self.auto_attach_attempted = false;
        }
        Some(active)
    }

    fn view(&self) -> Element<'_, Message> {
        let ui = UiContext::new(
            Appearance::themed(iced::Font::DEFAULT, palette::from_theme),
            Policy::detect(),
        );
        let game = self.detected.game.as_deref();
        let bundled = crate::standalone::available();
        let needs_bridge = self.detected.needs_bridge();
        let mut panel = column![text("Game installation").size(19)].spacing(8);
        if let Some(game) = game {
            let label = match (needs_bridge, self.detected.active) {
                (true, true) => "Install and restart",
                (true, false) => "Install and launch",
                (false, true) => "Attach",
                (false, false) => "Launch game & attach",
            };
            let enabled = !self.working
                && self.path_draft.is_none()
                && (bundled || self.detected.existing_ue4ss)
                && (self.detected.active && !needs_bridge || installation::can_launch(game));
            panel = panel.push(
                row![
                    text("FINAL FANTASY VII REBIRTH").size(16).width(Fill),
                    ui.button(label)
                        .tone(ButtonTone::Important)
                        .enabled(enabled)
                        .on_press(Message::Setup(SetupMessage::Run(Job::Connect)))
                        .build(),
                ]
                .spacing(12)
                .align_y(iced::Alignment::Center),
            );
        }
        let detected_path = game
            .map(|path| path.to_string_lossy().replace('/', "\\"))
            .unwrap_or_default();
        let path = self.path_draft.as_deref().unwrap_or(&detected_path);
        let input = ui
            .text_input("Rebirth installation folder", path)
            .size(14)
            .width(Fill);
        let input = if self.working {
            input
        } else {
            input
                .on_input(|value| Message::Setup(SetupMessage::EditPath(value)))
                .on_submit(Message::Setup(SetupMessage::Run(Job::SetPath)))
        };
        panel = panel.push(
            row![
                input.build(),
                ui.button("Browse…")
                    .enabled(!self.working)
                    .on_press(Message::Setup(SetupMessage::Run(Job::Browse)))
                    .build(),
            ]
            .spacing(12)
            .align_y(iced::Alignment::Center),
        );
        if self.path_draft.is_some() && !self.working {
            panel = panel.push(text("Press Enter to use this folder.").size(13));
        }
        if needs_bridge {
            let description = if self.detected.active {
                "Save your game first. rePoser will add its bridge to UE4SS and restart Rebirth."
            } else {
                "rePoser will add its bridge to the existing UE4SS installation."
            };
            panel = panel.push(text(description).size(13));
        }
        let panel: Element<'_, Message> = Panel::new(ui.appearance, panel)
            .padding(16)
            .width(Fill)
            .into();
        let mut content = column![text(super::APP_NAME).size(28), panel].spacing(16);
        if !bundled && !self.detected.existing_ue4ss {
            content = content.push(text("This build has no bundled UE4SS runtime."));
        }
        if !self.notice.is_empty() {
            content = content.push(text(&self.notice).size(13));
        }
        scrollable(container(content.max_width(850)).center_x(Fill).padding(28))
            .width(Fill)
            .height(Fill)
            .into()
    }
}

pub(super) fn app_data_dir() -> io::Result<PathBuf> {
    let home = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Local AppData is unavailable."))?;
    let current = home.join(super::APP_NAME);
    let legacy = home.join("RebirthCharacterPoseStudio");
    // Keep settings, favorites, and cached resources available to existing installs.
    if !current.exists() && legacy.is_dir() {
        return Ok(legacy);
    }
    Ok(current)
}

pub(super) fn prepare_decoder() -> io::Result<()> {
    use std::io::Write;
    const DECODER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/oo2core_9_win64.dll"));
    if DECODER.is_empty() {
        return Ok(());
    }
    let resources = app_data_dir()?.join("resources");
    fs::create_dir_all(&resources)?;
    let decoder = resources.join("oo2core_9_win64.dll");
    let install = |path: &Path, payload: &[u8]| -> io::Result<()> {
        if fs::read(path).as_deref().ok() != Some(payload) {
            let mut staged = tempfile::NamedTempFile::new_in(&resources)?;
            staged.write_all(payload)?;
            staged.persist(path).map_err(|error| error.error)?;
        }
        Ok(())
    };
    if crate::standalone::available() {
        let mut bundle = zip::ZipArchive::new(io::Cursor::new(crate::standalone::bundle()))?;
        if let Ok(mut entry) = bundle.by_name("VC143/vcruntime140.dll") {
            let mut payload = Vec::new();
            io::Read::read_to_end(&mut entry, &mut payload)?;
            install(&resources.join("vcruntime140.dll"), &payload)?;
        }
    }
    install(&decoder, DECODER)?;
    oodle_loader::set_decoder_path(decoder);
    Ok(())
}

pub(super) fn prepare_resources() -> io::Result<PathBuf> {
    prepare_decoder()?;
    let resources = app_data_dir()?.join("resources");
    fs::create_dir_all(&resources)?;
    let license = resources.join("retoc.LICENSE");
    if !license.exists() {
        fs::write(license, include_bytes!("../retoc.LICENSE"))?;
    }
    let font_license = resources.join("CascadiaMono.LICENSE");
    if !font_license.exists() {
        fs::write(
            font_license,
            include_bytes!("../assets/CascadiaMono.LICENSE"),
        )?;
    }
    let decoder_loader_license = resources.join("oodle_loader.LICENSE");
    if !decoder_loader_license.exists() {
        fs::write(
            decoder_loader_license,
            include_bytes!("../vendor/oodle_loader/LICENSE-MIT"),
        )?;
    }
    Ok(resources)
}
