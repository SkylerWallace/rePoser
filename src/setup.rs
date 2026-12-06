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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dependency {
    Ue4ss,
    Ue4ss1005Fix,
    Bridge,
}

impl Dependency {
    fn description(self) -> (&'static str, &'static str) {
        match self {
            Self::Ue4ss => ("Rebirth UE4SS", "Required for live posing and capture."),
            Self::Ue4ss1005Fix => (
                "UE4SS 1.005 compatibility fix",
                "Install the fix over RE-UE4SS FF7R, or use the 1.005 Compatible loader. Then recheck.",
            ),
            Self::Bridge => (
                "rePoser bridge",
                "Install the rePoser scripts into your existing UE4SS setup.",
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum SetupMessage {
    Recheck,
    PollGame,
    Browse,
    Download(Dependency),
    InstallArchive,
    Done(Job, Result<Option<Detected>, String>),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Job {
    Initial,
    Probe,
    Browse,
    Open,
    OpenFix,
    InstallBridge,
    RestartForBridge,
    InstallArchive,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Detected {
    pub game: Option<PathBuf>,
    pub loader: bool,
    pub needs_1005_fix: bool,
    pub bridge: bool,
    pub running: bool,
    pub active: bool,
}

impl Detected {
    fn core_ready(&self) -> bool {
        self.game.is_some() && self.loader && !self.needs_1005_fix && self.bridge
    }

    fn missing(&self) -> Vec<Dependency> {
        let mut missing = Vec::new();
        if self.game.is_some() {
            if !self.loader {
                missing.push(Dependency::Ue4ss);
            } else if self.needs_1005_fix {
                missing.push(Dependency::Ue4ss1005Fix);
            } else if !self.bridge {
                missing.push(Dependency::Bridge);
            }
        }
        missing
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
            detected: Detected::default(),
            working: false,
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
                if !self.setup.working
                    && self.setup.detected.core_ready()
                    && self.setup.detected.active
                {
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
        if self.setup.detected.core_ready() && !self.setup.working {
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
        let launcher = installation::configure_launcher(&desktop.game);
        let (mut studio, task) = Studio::boot(desktop);
        if let Err(error) = launcher {
            studio.notice = format!("Could not register the in-game rePoser hotkey. {error}");
        }
        self.studio_generation += 1;
        self.studio = Some(Box::new(studio));
        self.scope_studio_task(task)
    }
}

struct Setup {
    resources: PathBuf,
    explicit_game: Option<PathBuf>,
    detected: Detected,
    working: bool,
    notice: String,
}

impl Setup {
    fn start(&mut self, job: Job) -> Task<Message> {
        self.working = true;
        self.notice = match job {
            Job::Initial | Job::Probe => "Checking your installation…",
            Job::Browse => "Waiting for game folder selection…",
            Job::Open | Job::OpenFix => "Opening the official download page…",
            Job::RestartForBridge => "Closing Rebirth, updating the bridge, and relaunching…",
            Job::InstallBridge | Job::InstallArchive => "Waiting for the installer to finish…",
        }
        .into();
        let home = self.resources.parent().unwrap().to_path_buf();
        let preferred = self.explicit_game.clone();
        desktop::worker(
            move || {
                (
                    job,
                    installation::run(job, &home, preferred.as_deref())
                        .map_err(|error| error.to_string()),
                )
            },
            |(job, result)| Message::Setup(SetupMessage::Done(job, result)),
        )
    }

    fn update(&mut self, message: SetupMessage) -> Task<Message> {
        match message {
            SetupMessage::Done(job, result) => self.finish(job, result),
            _ if self.working => return Task::none(),
            SetupMessage::PollGame => {
                self.refresh_active();
            }
            SetupMessage::Recheck => return self.start(Job::Probe),
            SetupMessage::Browse => return self.start(Job::Browse),
            SetupMessage::Download(Dependency::Bridge) => {
                return self.start(if self.detected.running {
                    Job::RestartForBridge
                } else {
                    Job::InstallBridge
                });
            }
            SetupMessage::Download(Dependency::Ue4ss) => {
                return self.start(Job::Open);
            }
            SetupMessage::Download(Dependency::Ue4ss1005Fix) => {
                return self.start(Job::OpenFix);
            }
            SetupMessage::InstallArchive => {
                return self.start(Job::InstallArchive);
            }
        }
        Task::none()
    }

    fn refresh_active(&mut self) -> Option<bool> {
        let active = desktop::game_active_at(self.detected.game.as_deref()?).ok()?;
        self.detected.active = active;
        Some(active)
    }

    fn finish(&mut self, job: Job, result: Result<Option<Detected>, String>) {
        self.working = false;
        self.notice.clear();
        match result {
            Ok(Some(report)) => {
                self.detected = report;
                if self.detected.core_ready()
                    && !self.detected.active
                    && let Some(game) = &self.detected.game
                    && let Err(error) = installation::configure_launcher(game)
                {
                    self.notice = format!("Could not register the in-game rePoser hotkey. {error}");
                }
                if matches!(job, Job::Browse) {
                    self.explicit_game = self.detected.game.clone();
                }
            }
            Ok(_) => {}
            Err(error) => self.notice = error,
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let ui = UiContext::new(
            Appearance::themed(iced::Font::DEFAULT, palette::from_theme),
            Policy::detect(),
        );
        let action = |name, message, enabled| {
            ui.button(name)
                .enabled(enabled)
                .on_press(Message::Setup(message))
                .build()
        };
        let game = self
            .detected
            .game
            .as_ref()
            .map(|path| path.to_string_lossy().replace('/', "\\"));
        let game_label = game.as_deref().unwrap_or(if self.working {
            "Checking for Rebirth…"
        } else {
            "Rebirth was not detected."
        });
        let mut content = column![
            text(super::APP_NAME).size(28),
            text("Game installation").size(17),
            text(game_label.to_owned()),
            row![
                action("Browse for Rebirth…", SetupMessage::Browse, !self.working),
                action("Recheck", SetupMessage::Recheck, !self.working),
            ]
            .spacing(8),
        ]
        .spacing(14);
        for dependency in self.detected.missing() {
            let (label, description) = dependency.description();
            let install_allowed = !self.working
                && (!self.detected.running
                    || !matches!(dependency, Dependency::Ue4ss | Dependency::Bridge));
            let info = column![text(label).size(17), text(description).size(13)]
                .spacing(4)
                .width(Fill);
            let mut actions = row![info].spacing(8).align_y(iced::Alignment::Center);
            actions = actions.push(
                ui.button(if dependency == Dependency::Bridge {
                    if self.detected.running {
                        "Force-close, install, and relaunch Rebirth"
                    } else {
                        "Install bridge"
                    }
                } else {
                    "Download from Nexus"
                })
                .tone(ButtonTone::Important)
                .enabled(!self.working)
                .on_press(Message::Setup(SetupMessage::Download(dependency)))
                .build(),
            );
            let mut card = column![actions].spacing(8);
            if matches!(dependency, Dependency::Ue4ss) {
                card = card.push(column![
                    text("Download one archive for your Rebirth version.").size(13),
                    text("1.005 · Main files → UE4SS-Rebirth_FFVII_ReMenu (1.005 Compatible)").size(13),
                    text("1.004 · Optional files → UE4SS-Rebirth_FFVII_ReMenu (1.004 Compatible)").size(13),
                    text("1.003 or earlier · Main files → RE-UE4SS FF7R").size(13),
                    text("Choose Manual download on Nexus. Close Rebirth, then select the ZIP here.").size(13),
                ].spacing(4));
                card = card.push(action(
                    "Install downloaded ZIP…",
                    SetupMessage::InstallArchive,
                    install_allowed,
                ));
            }
            content = content.push(Element::from(
                Panel::new(ui.appearance, card).padding(12).width(Fill),
            ));
        }
        if self.detected.running && self.detected.missing().contains(&Dependency::Bridge) {
            content = content.push(
                text("Save your game first. Updating the bridge will force-close Rebirth.")
                    .size(13),
            );
        } else if self.detected.running && (!self.detected.loader || self.detected.needs_1005_fix) {
            content = content.push(
                text("Close Rebirth, then recheck to install the game-side dependencies.").size(13),
            );
        }
        if self.detected.core_ready() && !self.detected.active {
            content = content.push(text("Waiting for Rebirth…").size(17));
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

pub(super) fn prepare_resources() -> io::Result<PathBuf> {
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
    Ok(resources)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_reports_missing_game_side_dependencies() {
        let vanilla = Detected {
            game: Some(PathBuf::from("Rebirth")),
            ..Detected::default()
        };
        assert_eq!(vanilla.missing(), [Dependency::Ue4ss]);
        let studio = Detected {
            loader: true,
            bridge: true,
            ..vanilla
        };
        assert!(studio.core_ready());
        assert_eq!(studio.missing(), []);

        let unpatched = Detected {
            needs_1005_fix: true,
            ..studio
        };
        assert!(!unpatched.core_ready());
        assert_eq!(unpatched.missing(), [Dependency::Ue4ss1005Fix]);
    }
}
