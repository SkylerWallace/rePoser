use super::installation;
use super::{
    Message, Studio,
    desktop::{self, Desktop},
};
use crate::{
    settings::{Change, Controls, Preferences},
    updates,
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
    EditFuturePath(FutureGame, String),
    BrowseFuture(FutureGame),
    FutureFolder(FutureGame, Option<PathBuf>),
    PollGame,
    Done(Job, Result<Detected, String>),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum FutureGame {
    Remake,
    Revelations,
}

impl FutureGame {
    const ALL: [Self; 2] = [Self::Remake, Self::Revelations];

    fn name(self) -> &'static str {
        match self {
            Self::Remake => "FINAL FANTASY VII REMAKE",
            Self::Revelations => "FINAL FANTASY VII REVELATION",
        }
    }

    fn directory(self, p: &mut Preferences) -> &mut String {
        match self {
            Self::Remake => &mut p.remake_directory,
            Self::Revelations => &mut p.revelations_directory,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Detected {
    game: Option<PathBuf>,
    active: bool,
    bridge: Option<crate::bridge::Bridge>,
}

impl Detected {
    fn ready(&self) -> bool {
        self.active && self.bridge.is_some()
    }
}

pub(super) struct App {
    studio: Option<Box<Studio>>,
    studio_generation: u64,
    setup: Setup,
    settings: Controls,
    settings_error: Option<String>,
    update_handoff: updates::Handoff,
}

impl App {
    pub fn boot(
        resources: PathBuf,
        game: Option<PathBuf>,
        preferences: Preferences,
        settings_error: Option<String>,
        update_handoff: updates::Handoff,
    ) -> (Self, Task<Message>) {
        let mut setup = Setup {
            resources,
            explicit_game: game,
            path_draft: None,
            detected: Detected::default(),
            working: false,
            auto_attach_attempted: false,
            notice: String::new(),
        };
        let initial_update_check = if preferences.update_mode == updates::Mode::Manual {
            Task::none()
        } else {
            Task::done(Message::Update(updates::Message::Check(false)))
        };
        let task = Task::batch([setup.start(Job::Initial), initial_update_check]);
        (
            Self {
                studio: None,
                studio_generation: 0,
                setup,
                settings: Controls::new(preferences),
                settings_error,
                update_handoff,
            },
            task,
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        if let Some(studio) = &self.studio {
            studio.view(&self.settings)
        } else {
            self.setup
                .view(&self.settings, self.settings_error.as_deref())
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if let Message::Settings(change) = message {
            return self.change_settings(change);
        }
        if let Message::Update(update) = message {
            return self.update_release(update);
        }
        match message {
            Message::SaveWorkspace => {
                self.save_workspace();
                return Task::none();
            }
            Message::CloseWindow(_) => self.save_workspace(),
            _ => {}
        }
        if matches!(message, Message::CloseWindow(_))
            && (self.studio.is_some() || !self.setup.working)
            && self.settings.preferences.update_mode == updates::Mode::Update
        {
            let mut pending = self.update_handoff.lock().unwrap();
            if pending.is_none()
                && let Some(prepared) = self.settings.updates.prepared.take()
            {
                *pending = Some(updates::Install {
                    prepared,
                    restart: false,
                });
            }
        }
        if self.studio.is_some() {
            if matches!(
                message,
                Message::Setup(SetupMessage::PollGame) | Message::CloseWindow(_)
            ) && self.setup.refresh_active() == Some(false)
            {
                self.save_workspace();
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
            let workspace_drop = matches!(
                message,
                Message::Layout(crate::layout::LayoutMessage::DragPanel(
                    iced::widget::pane_grid::DragEvent::Dropped { .. },
                    _
                ))
            );
            let save = matches!(
                message,
                Message::Layout(
                    crate::layout::LayoutMessage::Sort(_)
                        | crate::layout::LayoutMessage::SortPose(_)
                        | crate::layout::LayoutMessage::ToggleColumn(..)
                ) | Message::Action(
                    crate::workflow::Action::NavigateSaved(_)
                        | crate::workflow::Action::WorldPlacement(_)
                        | crate::workflow::Action::Tracking(_)
                        | crate::workflow::Action::CapturePoseThumbnail(_)
                        | crate::workflow::Action::Physics(_)
                        | crate::workflow::Action::Portrait(_)
                        | crate::workflow::Action::ShopPortrait
                        | crate::workflow::Action::Lighting(_)
                        | crate::workflow::Action::EditLighting(
                            crate::lighting::Edit::Select(_)
                                | crate::lighting::Edit::Navigate(_)
                                | crate::lighting::Edit::Save
                                | crate::lighting::Edit::Add
                                | crate::lighting::Edit::Remove(_)
                                | crate::lighting::Edit::Value(..)
                                | crate::lighting::Edit::Text(..)
                        )
                        | crate::workflow::Action::Scale(_)
                        | crate::workflow::Action::MaxQuality(_)
                        | crate::workflow::Action::ShowFrame(_)
                        | crate::workflow::Action::Transparent(_)
                        | crate::workflow::Action::ScreenshotFolder(_)
                ) | Message::Job(
                    crate::workflow::JobResult::Folder(
                        crate::workflow::Folder::Screenshot,
                        Some(_)
                    ) | crate::workflow::JobResult::BlenderExecutable(Some(_))
                )
            );
            let studio = self.studio.as_mut().unwrap();
            let previous_folder = matches!(
                message,
                Message::Action(crate::workflow::Action::NavigateSaved(_))
            )
            .then(|| studio.saved_directory().to_owned());
            let task = studio.update(message);
            if save {
                let previous = self.settings.preferences.clone();
                studio.record_preferences(
                    &mut self.settings.preferences,
                    previous_folder.is_some_and(|folder| folder != studio.saved_directory()),
                );
                self.save_preferences(&previous);
            }
            if workspace_drop {
                self.save_workspace();
            }
            return self.scope_studio_task(task);
        }
        match message {
            Message::CloseWindow(id) if !self.setup.working => iced::window::close(id),
            Message::Setup(SetupMessage::EditFuturePath(game, path)) => {
                let previous = self.settings.preferences.clone();
                *game.directory(&mut self.settings.preferences) = path.replace('/', "\\");
                self.save_preferences(&previous);
                Task::none()
            }
            Message::Setup(SetupMessage::BrowseFuture(game)) => {
                let path = PathBuf::from(game.directory(&mut self.settings.preferences).as_str());
                desktop::worker(
                    move || (game, desktop::choose_folder(&path)),
                    |(game, path)| Message::Setup(SetupMessage::FutureFolder(game, path)),
                )
            }
            Message::Setup(SetupMessage::FutureFolder(game, Some(path))) => {
                self.update(Message::Setup(SetupMessage::EditFuturePath(
                    game,
                    path.to_string_lossy().into_owned(),
                )))
            }
            Message::Setup(SetupMessage::FutureFolder(_, None)) => Task::none(),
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

    fn change_settings(&mut self, change: Change) -> Task<Message> {
        if matches!(change, Change::ResetLayout)
            && let Some(studio) = &mut self.studio
        {
            studio.reset_workspace();
            self.save_workspace();
            return Task::none();
        }
        let previous = self.settings.preferences.clone();
        let p = &mut self.settings.preferences;
        match change {
            Change::Toggle => self.settings.open = !self.settings.open,
            Change::Close => self.settings.open = false,
            Change::AlwaysOnTop(value) => p.always_on_top = value,
            Change::Width(ref value) => {
                if value.len() <= 4 && value.bytes().all(|byte| byte.is_ascii_digit()) {
                    if let Ok(width) = value.parse::<u32>()
                        && (crate::settings::MIN_WIDTH..=crate::settings::MAX_WIDTH)
                            .contains(&width)
                    {
                        p.startup_width = width;
                    }
                    self.settings.width.clone_from(value);
                }
            }
            Change::ConfirmDelete(value) => p.confirm_delete = value,
            Change::AlternatingRows(value) => p.alternating_rows = value,
            Change::UpdateMode(mode) => p.update_mode = mode,
            Change::ResetLayout => p.panel_layout.clear(),
            Change::Restore => {
                *p = Preferences {
                    remake_directory: previous.remake_directory.clone(),
                    revelations_directory: previous.revelations_directory.clone(),
                    ..Preferences::default()
                };
                if let Some(studio) = &mut self.studio {
                    studio.restore_preferences(p);
                }
            }
        }
        if matches!(change, Change::Close | Change::Restore | Change::Toggle) {
            self.settings.width = p.startup_width.to_string();
        }
        if let Some(studio) = &mut self.studio {
            studio.set_display_preferences(p);
        }
        let level = p.level();
        let level_changed = previous.always_on_top != p.always_on_top;
        let update_mode = p.update_mode;
        let update_mode_changed = previous.update_mode != update_mode;
        self.save_preferences(&previous);
        let updater = if update_mode_changed && update_mode != updates::Mode::Manual {
            if update_mode == updates::Mode::Update && self.settings.updates.release.is_some() {
                self.download_update(false)
            } else {
                Task::done(Message::Update(updates::Message::Check(false)))
            }
        } else {
            Task::none()
        };
        let window = if level_changed {
            iced::window::latest()
                .then(move |id| id.map_or_else(Task::none, |id| iced::window::set_level(id, level)))
        } else {
            Task::none()
        };
        Task::batch([window, updater])
    }

    fn update_release(&mut self, message: updates::Message) -> Task<Message> {
        use updates::{Message as Update, Mode};
        let mode = self.settings.preferences.update_mode;
        let state = &mut self.settings.updates;
        match message {
            Update::Check(manual)
                if !state.busy && state.prepared.is_none() && (manual || mode != Mode::Manual) =>
            {
                state.busy = true;
                state.status = "Checking for updates…".into();
                return desktop::worker(
                    move || (updates::check(), manual),
                    |(result, manual)| Message::Update(Update::Checked(result, manual)),
                );
            }
            Update::Checked(result, manual) => {
                state.busy = false;
                match result {
                    Ok(Some(release)) => {
                        state.status = format!("{} is available.", release.tag);
                        state.release = Some(release);
                        if !manual && mode == Mode::Update {
                            return self.download_update(false);
                        }
                    }
                    Ok(None) => {
                        state.release = None;
                        state.prepared = None;
                        state.status = "rePoser is up to date.".into();
                    }
                    Err(error) => state.status = format!("Could not check for updates. {error}"),
                }
            }
            Update::Install => return self.download_update(true),
            Update::Downloaded(result, restart) => {
                state.busy = false;
                match result {
                    Ok(prepared) => {
                        state.prepared = Some(prepared);
                        state.restart_requested = restart;
                        state.status = if mode == Mode::Update && !restart && self.studio.is_some()
                        {
                            "Update ready. It will install when you close rePoser.".into()
                        } else {
                            "Update ready.".into()
                        };
                        return Task::done(Message::Update(Update::ApplyWhenIdle));
                    }
                    Err(error) => state.status = format!("Could not download update. {error}"),
                }
            }
            Update::ApplyWhenIdle if self.should_restart_for_update() => {
                return iced::window::latest().map(|id| Message::Update(Update::Restart(id)));
            }
            Update::Restart(Some(id)) if self.should_restart_for_update() => {
                let state = &mut self.settings.updates;
                if let Some(prepared) = state.prepared.take() {
                    state.busy = true;
                    state.status = "Restarting rePoser…".into();
                    *self.update_handoff.lock().unwrap() = Some(updates::Install {
                        prepared,
                        restart: true,
                    });
                    return self.update(Message::CloseWindow(id));
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn should_restart_for_update(&self) -> bool {
        let state = &self.settings.updates;
        state.prepared.is_some()
            && !state.busy
            && (self.studio.is_some() || !self.setup.working)
            && (state.restart_requested
                || (self.settings.preferences.update_mode == updates::Mode::Update
                    && self.studio.is_none()))
    }

    fn download_update(&mut self, restart: bool) -> Task<Message> {
        let state = &mut self.settings.updates;
        if state.busy {
            return Task::none();
        }
        if state.prepared.is_some() {
            state.restart_requested |= restart;
            return Task::done(Message::Update(updates::Message::ApplyWhenIdle));
        }
        if let Some(release) = state.release.clone() {
            state.busy = true;
            state.status = format!("Downloading {}…", release.tag);
            return desktop::worker(
                move || (updates::download(release), restart),
                |(result, restart)| Message::Update(updates::Message::Downloaded(result, restart)),
            );
        }
        Task::none()
    }

    fn save_workspace(&mut self) {
        let Some(studio) = &self.studio else {
            return;
        };
        let layout = studio.saved_workspace();
        if self.settings.preferences.panel_layout == layout {
            return;
        }
        let previous = self.settings.preferences.clone();
        self.settings.preferences.panel_layout = layout;
        if !self.save_preferences(&previous) {
            self.settings.preferences.panel_layout = previous.panel_layout;
        }
    }

    fn save_preferences(&mut self, previous: &Preferences) -> bool {
        if &self.settings.preferences == previous {
            return true;
        }
        self.settings_error = None;
        if let Err(error) = self.settings.preferences.save() {
            if let Some(studio) = &mut self.studio {
                studio.settings_error(error);
            } else {
                self.settings_error = Some(format!("Could not save settings. {error}"));
            }
            return false;
        }
        true
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let current = self.studio.as_ref().map_or_else(
            || iced::window::close_requests().map(Message::CloseWindow),
            |studio| studio.subscription(),
        );
        let game = if self.setup.detected.game.is_some() && !self.setup.working {
            iced::time::every(std::time::Duration::from_millis(500))
                .map(|_| Message::Setup(SetupMessage::PollGame))
        } else {
            Subscription::none()
        };
        let check = if self.settings.preferences.update_mode != updates::Mode::Manual {
            iced::time::every(updates::CHECK_INTERVAL)
                .map(|_| Message::Update(updates::Message::Check(false)))
        } else {
            Subscription::none()
        };
        let apply = if self.settings.updates.prepared.is_some()
            && (self.settings.updates.restart_requested
                || (self.settings.preferences.update_mode == updates::Mode::Update
                    && self.studio.is_none()))
        {
            iced::time::every(std::time::Duration::from_secs(1))
                .map(|_| Message::Update(updates::Message::ApplyWhenIdle))
        } else {
            Subscription::none()
        };
        Subscription::batch([current, game, check, apply])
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
        let (studio, task) = Studio::boot(desktop, bridge, &self.settings.preferences);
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
            SetupMessage::EditFuturePath(..)
            | SetupMessage::BrowseFuture(_)
            | SetupMessage::FutureFolder(..) => {}
        }
        if !self.working
            && self.detected.active
            && self.detected.bridge.is_none()
            && self.path_draft.is_none()
            && !self.auto_attach_attempted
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

    fn view<'a>(
        &'a self,
        settings: &'a Controls,
        settings_error: Option<&'a str>,
    ) -> Element<'a, Message> {
        let ui = UiContext::new(
            Appearance::themed(iced::Font::DEFAULT, palette::from_theme),
            Policy::detect(),
        );
        let preferences = &settings.preferences;
        let game = self.detected.game.as_deref();
        let mut panel = column![text("Game installation").size(19)].spacing(8);
        {
            let label = if self.detected.active {
                "Attach"
            } else {
                "Launch game & attach"
            };
            let enabled = !self.working
                && self.path_draft.is_none()
                && (self.detected.active || game.is_some_and(installation::can_launch));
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
        for title in FutureGame::ALL {
            let directory = match title {
                FutureGame::Remake => &preferences.remake_directory,
                FutureGame::Revelations => &preferences.revelations_directory,
            };
            panel = panel.push(
                column![
                    row![
                        text(title.name()).size(16).width(Fill),
                        ui.button("Launch")
                            .tone(ButtonTone::Important)
                            .enabled(false)
                            .build(),
                    ]
                    .spacing(12)
                    .align_y(iced::Center),
                    row![
                        ui.text_input("Game installation folder", directory)
                            .size(14)
                            .width(Fill)
                            .on_input(move |value| Message::Setup(SetupMessage::EditFuturePath(
                                title, value
                            )))
                            .build(),
                        ui.button("Browse…")
                            .on_press(Message::Setup(SetupMessage::BrowseFuture(title)))
                            .build(),
                    ]
                    .spacing(12)
                    .align_y(iced::Center),
                ]
                .spacing(8)
                .padding(iced::Padding::default().top(8)),
            );
        }
        let panel: Element<'_, Message> = Panel::new(ui.appearance, panel)
            .padding(16)
            .width(Fill)
            .into();
        let header = row![
            text(super::APP_NAME).size(28).width(Fill),
            settings.button(ui)
        ]
        .align_y(iced::Center);
        let mut content = column![header, panel].spacing(16);
        if !self.notice.is_empty() {
            content = content.push(text(&self.notice).size(13));
        }
        if let Some(error) = settings_error {
            content = content.push(text(error).size(13));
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
    let licenses: [(&str, &[u8]); 4] = [
        ("retoc.LICENSE", include_bytes!("../retoc.LICENSE")),
        (
            "CascadiaMono.LICENSE",
            include_bytes!("../assets/CascadiaMono.LICENSE"),
        ),
        ("Lua.LICENSE", include_bytes!("../vendor/lua/LICENSE")),
        (
            "rebirth_addr.LICENSE",
            include_bytes!("../vendor/rebirth_addr/LICENSE"),
        ),
    ];
    for (name, contents) in licenses {
        let license = resources.join(name);
        if !license.exists() {
            fs::write(license, contents)?;
        }
    }
    Ok(resources)
}
