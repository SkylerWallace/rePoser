use super::{
    Message,
    bridge::{Bridge, Lease},
    capture::Capture,
    desktop::{self, Desktop, Frame, SavedPose},
    layout::{Layout, LayoutMessage},
    pose_editor::PoseEditor,
    valid_object,
};
use iced::{Element, Subscription, Task, window};
use std::{
    collections::VecDeque,
    fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const CHARACTERS: [&str; 11] = [
    "Cloud",
    "Barret",
    "Tifa",
    "Aerith",
    "Red XIII",
    "Yuffie",
    "Cait Sith",
    "Zack",
    "Sephiroth",
    "Vincent",
    "Cid",
];
const IDS: [&str; 11] = [
    "PC0000", "PC0001", "PC0002", "PC0003", "PC0004", "PC0005", "PC0007", "PC0009", "PC0010",
    "PC0011", "PC0012",
];
pub const LIGHTING: [&str; 10] = [
    "Vanilla Portrait",
    "Softbox & Fill",
    "Single White Key",
    "Amber Night - Deep",
    "Amber Night - Lifted",
    "Blue Daylight",
    "Amber Softbox",
    "Cool Rim",
    "Dramatic Side Light",
    "No lighting",
];
const LIGHTING_KEYS: [&str; LIGHTING.len()] = [
    "vanilla",
    "soft",
    "neutral",
    "gold",
    "gold_bright",
    "blue_daylight",
    "amber_softbox",
    "cool_rim",
    "side",
    "none",
];
pub const FOV_RANGE: std::ops::RangeInclusive<i32> = 15..=100;
const DEFAULT_FOV: i32 = 45;
const AXIS_LIMITS: [i32; 6] = [180, 100, 250, 100, 30, 180];
const CAMERA_AXIS_LIMITS: [i32; 6] = [180, 400, 400, 400, 30, 180];
pub const TRACKING_MODES: [&str; 4] = ["Fixed", "Face", "Chest", "Face & chest blend"];
const TRACKING_KEYS: [&str; 4] = ["fixed", "face", "chest", "face_chest"];
pub const DEFAULT_TRACKING: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outfit {
    pub path: String,
    pub label: String,
}
impl std::fmt::Display for Outfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Folder {
    Saved,
    Pose,
    Screenshot,
}

#[derive(Debug, Clone)]
pub enum Action {
    Character(usize),
    Outfit(Outfit),
    ApplyMesh,
    Discover,
    SelectScene(&'static str),
    PlayPause,
    Step(bool),
    StepSize(String),
    FullScene(bool),
    Axis(usize, i32),
    AxisText(usize, String),
    ResetCamera,
    Tracking(usize),
    KeyboardCamera(bool),
    ModelSliders(bool),
    FieldOfView(i32),
    FieldOfViewText(String),
    HideParty(bool),
    WorldPlacement(bool),
    Physics(bool),
    Wind(bool),
    SavedSearch(String),
    SavedFolder(String),
    SelectPose(SavedPose),
    SelectBone(usize),
    ExpandBone(usize),
    RotateBone(usize, usize, i32),
    ResetBone(usize, bool),
    RotateBoneText(usize, usize, String),
    PoseName(String),
    PoseFolder(String),
    ScreenshotFolder(String),
    SavePose,
    CapturePoseThumbnail(bool),
    Folder(Folder),
    Portrait(bool),
    Lighting(usize),
    Scale(u32),
    MaxQuality(bool),
    Size(String),
    ShowFrame(bool),
    Transparent(bool),
    ShopPortrait,
    Screenshot,
}

#[derive(Debug, Clone)]
pub enum JobResult {
    Scene {
        mesh: String,
        data: Result<String, String>,
    },
    Meshes(usize, Result<String, String>),
    Folder(Folder, Option<PathBuf>),
    Export(String, Result<String, String>),
}

enum Effect {
    None,
    Scene(String),
    Outfit,
    CheckBridge,
    Saved(PathBuf),
    EditorSample,
    EditorPreview(String),
    Save(PathBuf, bool),
    PoseThumbnail(PathBuf),
    Screenshot(Capture),
    Close,
}

struct Command {
    action: &'static str,
    args: String,
    effect: Effect,
}
struct Request {
    id: String,
    command: Command,
    sent: Instant,
}

pub struct Studio {
    bridge: Bridge,
    bridge_ready: bool,
    pub editor_supported: bool,
    lease: Option<Lease>,
    desktop: Desktop,
    frame: Option<Frame>,
    frame_mode: &'static str,
    geometry: Option<String>,
    last_geometry_read: Instant,
    framing: String,
    request: Option<Request>,
    queue: VecDeque<Command>,
    closing: Option<window::Id>,
    close_started: Option<Instant>,
    discover_jobs: usize,
    folder_jobs: usize,
    animation_frame: Instant,
    started_at: Instant,
    position_sampled_at: Instant,
    session: Option<String>,
    seek_pending: bool,
    scrub_at: Option<Instant>,
    blocked_since: Option<Instant>,
    preparing: bool,
    exporting: bool,
    preview_may_exist: bool,
    pub(super) paused: bool,
    auto_outfit: bool,
    last_outfit_probe: Option<Instant>,
    last_status: Instant,
    layout: Layout,
    pub installed: bool,
    pub character: usize,
    active_character: usize,
    pub mesh: String,
    pub outfits: Vec<Outfit>,
    pub active: bool,
    pub is_scene: bool,
    pub in_shot: bool,
    pub duration: u32,
    pub position: u32,
    pub original: Option<u32>,
    pub jumps: Vec<u32>,
    pub playing: bool,
    pub full_scene: bool,
    pub step: String,
    pub axes: [i32; 6],
    pub axis_text: [String; 6],
    pub tracking: usize,
    pub keyboard_camera: bool,
    pub model_sliders: bool,
    pub fov: i32,
    pub fov_text: String,
    pub hide_party: bool,
    model_axes: [i32; 6],
    camera_remainder: [f64; 6],
    camera_look: [f64; 2],
    camera_keys_held: u16,
    pub world_placement: bool,
    pub physics: bool,
    pub wind: bool,
    pub saved_folder: PathBuf,
    legacy_pose_folders: Vec<PathBuf>,
    pub pose_folder: PathBuf,
    pub screenshot_folder: PathBuf,
    pub poses: Vec<SavedPose>,
    pub selected_pose: Option<SavedPose>,
    pub pose_editor: Option<PoseEditor>,
    editor_applied: bool,
    editor_sample_attempted: bool,
    pub saved_search: String,
    pub pose_name: String,
    pub capture_pose_thumbnail: bool,
    pub portrait: bool,
    pub lighting: usize,
    pub scale: u32,
    pub max_quality: bool,
    pub output_size: String,
    pub show_frame: bool,
    pub transparent: bool,
    pub shop_portrait: bool,
    pub notice: String,
}

impl Studio {
    pub fn boot(desktop: Desktop, bridge: Bridge) -> (Self, Task<Message>) {
        let installed = bridge.installed();
        let folder = bridge.folder().to_owned();
        let (output_folder, legacy_pose_folders) = match desktop::documents_folder() {
            Ok(documents) => {
                let output = documents.join(super::APP_NAME);
                let legacy = vec![
                    output.join("Saved Poses"),
                    documents.join("Rebirth Character Pose Studio/Saved Poses"),
                    folder,
                ];
                (output, legacy)
            }
            Err(_) => (folder, Vec::new()),
        };
        let mut studio = Self {
            bridge,
            bridge_ready: false,
            editor_supported: false,
            lease: None,
            desktop,
            frame: None,
            frame_mode: "off",
            geometry: None,
            last_geometry_read: Instant::now(),
            framing: String::new(),
            request: None,
            queue: VecDeque::new(),
            closing: None,
            close_started: None,
            discover_jobs: 0,
            folder_jobs: 0,
            animation_frame: Instant::now(),
            started_at: Instant::now(),
            position_sampled_at: Instant::now(),
            session: None,
            seek_pending: false,
            scrub_at: None,
            blocked_since: None,
            preparing: false,
            exporting: false,
            preview_may_exist: false,
            paused: false,
            auto_outfit: installed,
            last_outfit_probe: None,
            last_status: Instant::now(),
            layout: Layout::new(),
            installed,
            character: 2,
            active_character: 2,
            mesh: String::new(),
            outfits: Vec::new(),
            active: false,
            is_scene: false,
            in_shot: true,
            duration: 0,
            position: 0,
            original: None,
            jumps: Vec::new(),
            playing: false,
            full_scene: false,
            step: "0.2".into(),
            axes: [0; 6],
            axis_text: std::array::from_fn(|_| "0".into()),
            tracking: DEFAULT_TRACKING,
            keyboard_camera: false,
            model_sliders: true,
            fov: DEFAULT_FOV,
            fov_text: DEFAULT_FOV.to_string(),
            hide_party: false,
            model_axes: [0; 6],
            camera_remainder: [0.; 6],
            camera_look: [0.; 2],
            camera_keys_held: 0,
            world_placement: false,
            physics: true,
            wind: false,
            saved_folder: output_folder.clone(),
            legacy_pose_folders,
            pose_folder: output_folder.clone(),
            screenshot_folder: output_folder,
            poses: Vec::new(),
            selected_pose: None,
            pose_editor: None,
            editor_applied: false,
            editor_sample_attempted: false,
            saved_search: String::new(),
            pose_name: String::new(),
            capture_pose_thumbnail: true,
            portrait: true,
            lighting: 0,
            scale: 2,
            max_quality: false,
            output_size: "Automatic".into(),
            show_frame: true,
            transparent: true,
            shop_portrait: false,
            notice: if installed {
                "Choose a cutscene or saved pose.".into()
            } else {
                "The rePoser UE4SS bridge is missing.".into()
            },
        };
        studio.stock_outfits();
        studio.refresh_poses();
        let task = studio.discover();
        (studio, task)
    }

    pub fn view(&self) -> Element<'_, Message> {
        self.layout.view(self)
    }

    pub fn busy(&self) -> bool {
        self.busy_with(|effect| !matches!(effect, Effect::None))
    }

    pub fn busy_except_pose_updates(&self) -> bool {
        self.busy_with(|effect| !matches!(effect, Effect::None | Effect::EditorPreview(_)))
    }

    fn busy_with(&self, blocking: impl Fn(&Effect) -> bool) -> bool {
        self.preparing
            || self.exporting
            || self.closing.is_some()
            || self
                .request
                .as_ref()
                .is_some_and(|r| blocking(&r.command.effect))
            || self.queue.iter().any(|c| blocking(&c.effect))
    }

    pub fn can_save_pose(&self) -> bool {
        self.active
            && self.in_shot
            && !self.busy()
            && (self.session.is_some() || (self.editor_applied && self.pose_editor.is_some()))
    }

    pub fn can_edit_pose(&self) -> bool {
        self.editor_supported
            && self.active
            && !self.paused
            && !self.preparing
            && !self.exporting
            && self.closing.is_none()
            && self
                .request
                .iter()
                .map(|request| &request.command)
                .chain(&self.queue)
                .all(|command| {
                    command.action != "model"
                        && matches!(command.effect, Effect::None | Effect::EditorPreview(_))
                })
    }

    pub fn activity(&self) -> Option<&'static str> {
        if self.closing.is_some() {
            return Some("Restoring Rebirth…");
        }
        if self.exporting {
            return Some("Exporting screenshot…");
        }
        if self.preparing {
            return Some("Reading cutscene timing…");
        }
        let pending = self
            .request
            .iter()
            .map(|request| &request.command)
            .chain(self.queue.iter())
            .find_map(|command| match &command.effect {
                Effect::CheckBridge => Some("Connecting to Rebirth…"),
                Effect::Scene(_) => Some("Loading cutscene and animations…"),
                Effect::Outfit => Some("Loading character model…"),
                Effect::Saved(_) => Some("Loading saved pose…"),
                Effect::EditorSample => Some("Reading preview bones…"),
                Effect::Save(..) => Some("Saving pose…"),
                Effect::PoseThumbnail(_) => Some("Capturing pose thumbnail…"),
                Effect::Screenshot(_) => Some("Capturing screenshot…"),
                Effect::Close => Some("Restoring Rebirth…"),
                Effect::None if command.action == "model" => Some("Loading character model…"),
                Effect::None if command.action == "play" => Some("Preparing cutscene playback…"),
                Effect::None if command.action == "lighting" => Some("Applying lighting…"),
                Effect::None if command.action == "screenshot_done" => {
                    Some("Restoring capture settings…")
                }
                _ => None,
            });
        pending.or_else(|| {
            if self.discover_jobs > 0 {
                Some("Finding character models…")
            } else if self.folder_jobs > 0 {
                Some("Waiting for folder selection…")
            } else {
                None
            }
        })
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            window::close_requests().map(Message::CloseWindow),
            window::resize_events()
                .map(|(_, size)| Message::Layout(LayoutMessage::Resize(size.width))),
        ];
        if self.request.is_some()
            || !self.queue.is_empty()
            || self.seek_pending
            || self.scrub_at.is_some()
            || self.closing.is_some()
        {
            subscriptions.push(iced::time::every(Duration::from_millis(16)).map(|_| Message::Tick));
        } else if self.active {
            subscriptions
                .push(iced::time::every(Duration::from_millis(220)).map(|_| Message::Tick));
        } else if self.auto_outfit {
            subscriptions
                .push(iced::time::every(Duration::from_millis(600)).map(|_| Message::Tick));
        }
        if self.playing
            || (self.activity().is_some() && sk_iced::motion::Policy::detect().enabled())
        {
            subscriptions
                .push(iced::time::every(Duration::from_millis(16)).map(Message::AnimationFrame));
        }
        if self.keyboard_camera {
            subscriptions.push(iced::event::listen_with(super::camera_keys::event));
            subscriptions
                .push(iced::time::every(Duration::from_millis(16)).map(|_| Message::CameraTick));
        }
        Subscription::batch(subscriptions)
    }

    pub(super) fn finish_after_game_exit(mut self) -> Option<window::Id> {
        if let Some(request) = self.request.take() {
            self.bridge.withdraw(&request.id);
        }
        self.closing
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Setup(_) | Message::StudioTask(_, _) => {}
            Message::Layout(message) => {
                if matches!(
                    &message,
                    LayoutMessage::Page(super::layout::Page::PoseEditor)
                ) && !self.layout.editing_pose()
                {
                    self.editor_sample_attempted = false;
                }
                if let Err(error) = self.layout.update(message) {
                    self.notice = format!("Could not save favorites. {error}");
                }
            }
            Message::Mesh(value) => self.mesh = value,
            Message::Seek(value) => self.seek(value),
            Message::SeekDone => self.finish_seek(),
            Message::ToggleStudioPause if !self.busy_except_pose_updates() => {
                if self.paused && self.check_mesh() {
                    self.paused = false;
                    self.open_outfit();
                } else if !self.paused && self.active {
                    self.paused = true;
                    self.close_preview();
                }
            }
            Message::ToggleStudioPause => {}
            Message::CloseWindow(id) => {
                if !self.preview_may_exist
                    && self.lease.is_none()
                    && self.request.is_none()
                    && !self.preparing
                    && !self.exporting
                {
                    return window::close(id);
                }
                self.closing = Some(id);
                self.close_started.get_or_insert_with(Instant::now);
                self.close_preview();
            }
            Message::Action(action) => return self.action(action),
            Message::Job(job) => self.finish_job(job),
            Message::Tick => return self.tick(),
            Message::CameraInput(input) => self.camera_input(input),
            Message::CameraTick => self.move_camera(),
            Message::AnimationFrame(now) => self.animation_frame = now,
        }
        Task::none()
    }

    fn action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Character(index) if index < IDS.len() && !self.busy() => {
                self.clear_pose_editor();
                self.character = index;
                self.layout.set_character(IDS[index]);
                self.stock_outfits();
                self.auto_outfit = self.installed && !self.paused;
                self.last_outfit_probe = None;
                self.refresh_poses();
                return self.discover();
            }
            Action::Outfit(outfit) => {
                self.mesh = outfit.path;
                self.apply_mesh();
            }
            Action::ApplyMesh => self.apply_mesh(),
            Action::Discover => return self.discover(),
            Action::SelectScene(scene)
                if !self.paused && !self.busy() && self.installed && self.check_mesh() =>
            {
                self.layout.select_scene(scene);
                self.auto_outfit = false;
                let desktop = self.desktop.clone();
                let character = IDS[self.character];
                let mesh = self.mesh.trim().to_owned();
                self.preparing = true;
                self.notice = format!("Reading authored timing for {scene}…");
                return desktop::worker(
                    move || JobResult::Scene {
                        mesh,
                        data: desktop.scene(scene, character),
                    },
                    Message::Job,
                );
            }
            Action::PlayPause if self.session.is_some() && !self.busy() => {
                self.clear_pose_editor();
                self.seek_pending = false;
                self.finish_seek();
                let action = if self.playing { "pause" } else { "play" };
                self.control(action, "");
            }
            Action::Step(forward) if self.session.is_some() => {
                if let Ok(seconds) = self.step.parse::<f64>()
                    && (0.001..=60.0).contains(&seconds)
                {
                    let milliseconds = (seconds * 1000.).round() as u32;
                    self.seek(if forward {
                        self.position.saturating_add(milliseconds)
                    } else {
                        self.position.saturating_sub(milliseconds)
                    });
                    self.finish_seek();
                } else {
                    self.notice = "Enter a timeline step from 0.001 to 60 seconds.".into();
                }
            }
            Action::StepSize(value) => self.step = value,
            Action::FullScene(value) if self.is_scene && !self.busy() => {
                self.clear_pose_editor();
                self.playing = false;
                self.seek_pending = false;
                self.scrub_at = None;
                self.control("timeline", if value { "full" } else { "character" });
            }
            Action::Axis(index, value) if index < AXIS_LIMITS.len() && self.active => {
                self.set_view_axis(index, value);
                self.axis_text[index] = self.slider_axes()[index].to_string();
            }
            Action::AxisText(index, text) if index < AXIS_LIMITS.len() && self.active => {
                if let Ok(value) = text.parse::<i32>() {
                    self.set_view_axis(index, value);
                }
                self.axis_text[index] = text;
            }
            Action::ModelSliders(model) => {
                self.model_sliders = model;
                self.axis_text = self.slider_axes().map(|value| value.to_string());
            }
            Action::FieldOfView(degrees) if self.active => {
                self.set_fov(degrees);
                self.fov_text = self.fov.to_string();
            }
            Action::FieldOfViewText(text) if self.active => {
                if let Ok(degrees) = text.parse::<i32>() {
                    self.set_fov(degrees);
                }
                self.fov_text = text;
            }
            Action::HideParty(value) => {
                self.hide_party = value;
                if self.active {
                    self.control("hide_party", on_off(value));
                }
            }
            Action::WorldPlacement(world) => {
                self.world_placement = world;
                if self.active {
                    self.control("placement", if world { "world" } else { "stage" });
                }
            }
            Action::KeyboardCamera(enabled) if !enabled || (self.active && !self.busy()) => {
                self.keyboard_camera = enabled;
                self.camera_remainder = [0.; 6];
                self.camera_keys_held = 0;
            }
            Action::Tracking(mode) if mode < TRACKING_KEYS.len() => {
                self.tracking = mode;
                if self.active {
                    self.control("tracking", TRACKING_KEYS[mode]);
                }
            }
            Action::ResetCamera if self.active => {
                self.set_fov(DEFAULT_FOV);
                self.fov_text = DEFAULT_FOV.to_string();
                self.model_axes = [0; 6];
                self.axes = [0; 6];
                self.camera_look = [0.; 2];
                self.camera_remainder = [0.; 6];
                self.control("model_transform", "0,0,0,0,0,0");
                self.control("reset_camera", "");
                self.axis_text = std::array::from_fn(|_| "0".into());
            }
            Action::Physics(value) => {
                self.physics = value;
                if self.active {
                    self.control("physics", on_off(value));
                }
            }
            Action::Wind(value) => {
                self.wind = value;
                if self.active {
                    self.control("wind", on_off(value));
                }
            }
            Action::SavedSearch(value) => self.saved_search = value,
            Action::SavedFolder(value) => self.set_saved_folder(PathBuf::from(value)),
            Action::SelectPose(pose)
                if !self.paused && self.installed && !self.busy() && self.check_mesh() =>
            {
                self.auto_outfit = false;
                self.active_character = self.character;
                self.selected_pose = Some(pose.clone());
                self.enqueue(
                    "saved_pose",
                    self.mesh.trim().to_owned(),
                    Effect::Saved(pose.path),
                );
            }
            Action::PoseName(value) => self.pose_name = value,
            Action::CapturePoseThumbnail(enabled) => self.capture_pose_thumbnail = enabled,
            Action::SelectBone(index) => {
                if let Some(editor) = &mut self.pose_editor
                    && index < editor.bones.len()
                {
                    editor.selected = Some(index);
                }
            }
            Action::ExpandBone(index) => {
                if let Some(expanded) = self
                    .pose_editor
                    .as_mut()
                    .and_then(|editor| editor.expanded.get_mut(index))
                {
                    *expanded = !*expanded;
                }
            }
            Action::RotateBone(index, axis, value) => {
                self.edit_bone_angle(index, axis, value.to_string());
            }
            Action::RotateBoneText(index, axis, value) => {
                self.edit_bone_angle(index, axis, value);
            }
            Action::ResetBone(index, branch) if self.can_edit_pose() => {
                if let Some(editor) = &mut self.pose_editor
                    && index < editor.bones.len()
                {
                    let mut changed = false;
                    let mut reset = vec![false; editor.bones.len()];
                    for (current, bone) in editor.bones.iter_mut().enumerate().skip(index) {
                        reset[current] = current == index
                            || (branch && bone.parent.is_some_and(|parent| reset[parent]));
                        if reset[current] {
                            changed |= bone.angles != [0; 3];
                            bone.angles = [0; 3];
                            bone.angle_text = std::array::from_fn(|_| "0".into());
                        }
                    }
                    if changed {
                        self.preview_editor_pose();
                    }
                }
            }
            Action::PoseFolder(value) => self.pose_folder = PathBuf::from(value),
            Action::ScreenshotFolder(value) => self.screenshot_folder = PathBuf::from(value),
            Action::SavePose if self.can_save_pose() => {
                if let Some(target) = self.pose_target() {
                    if let Some(editor) = self.pose_editor.as_ref().filter(|_| self.editor_applied)
                    {
                        match desktop::save_pose_snapshot(&target, &editor.snapshot()) {
                            Ok(()) => self.finish_pose_save(target, self.capture_pose_thumbnail),
                            Err(error) => self.notice = format!("Could not save pose. {error}"),
                        }
                    } else {
                        self.playing = false;
                        self.finish_seek();
                        self.enqueue(
                            "capture",
                            String::new(),
                            Effect::Save(target, self.capture_pose_thumbnail),
                        );
                    }
                }
            }
            Action::Folder(folder) => {
                self.folder_jobs += 1;
                let initial = match folder {
                    Folder::Saved => &self.saved_folder,
                    Folder::Pose => &self.pose_folder,
                    Folder::Screenshot => &self.screenshot_folder,
                }
                .clone();
                return desktop::worker(
                    move || JobResult::Folder(folder, desktop::choose_folder(&initial)),
                    Message::Job,
                );
            }
            mode @ (Action::Portrait(_) | Action::ShopPortrait) => {
                self.shop_portrait = matches!(mode, Action::ShopPortrait);
                self.portrait = !matches!(mode, Action::Portrait(false));
                self.output_size = "Automatic".into();
                self.framing.clear();
                self.update_frame();
            }
            Action::Lighting(index) if index < LIGHTING.len() => {
                self.lighting = index;
                if self.active {
                    self.control("lighting", LIGHTING_KEYS[index]);
                }
            }
            Action::Scale(value) => {
                self.scale = value;
                self.output_size = "Automatic".into();
            }
            Action::MaxQuality(value) => self.max_quality = value,
            Action::Size(value) => self.output_size = value,
            Action::ShowFrame(value) => {
                self.show_frame = value;
                self.update_frame();
            }
            Action::Transparent(value) => self.transparent = value,
            Action::Screenshot if self.active && self.in_shot && !self.busy() => {
                if let Err(error) = self.screenshot() {
                    self.notice = error;
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn pose_target(&mut self) -> Option<PathBuf> {
        if self.pose_name.is_empty()
            || !self
                .pose_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            self.notice = "Use letters, numbers, hyphens, or underscores in the pose name.".into();
            return None;
        }
        if !self.pose_folder.is_absolute() {
            self.notice = "Enter a full path for the pose output folder.".into();
            return None;
        }
        let target = self
            .pose_folder
            .join(format!("pose-{}.tsv", self.pose_name));
        if target.exists() {
            self.notice = "A pose with that name already exists.".into();
            return None;
        }
        Some(target)
    }

    fn edit_bone_angle(&mut self, index: usize, axis: usize, text: String) {
        if !self.can_edit_pose() {
            return;
        }
        let Some(bone) = self
            .pose_editor
            .as_mut()
            .and_then(|editor| editor.bones.get_mut(index))
        else {
            return;
        };
        let Some(angle) = bone.angles.get_mut(axis) else {
            return;
        };
        if text.is_empty() || text == "-" {
            bone.angle_text[axis] = text;
        } else if let Ok(parsed) = text.parse::<i32>() {
            let value = parsed.clamp(-180, 180);
            bone.angle_text[axis] = if value == parsed {
                text
            } else {
                value.to_string()
            };
            if *angle != value {
                *angle = value;
                self.preview_editor_pose();
            }
        }
    }

    fn preview_editor_pose(&mut self) {
        let Some(editor) = &self.pose_editor else {
            return;
        };
        let snapshot = editor.snapshot();
        if let Some(command) = self
            .queue
            .iter_mut()
            .find(|command| command.action == "editor_preview")
        {
            command.effect = Effect::EditorPreview(snapshot);
        } else {
            let mesh = editor.mesh.clone();
            self.playing = false;
            self.finish_seek();
            self.enqueue("editor_preview", mesh, Effect::EditorPreview(snapshot));
        }
    }

    fn enqueue(&mut self, action: &'static str, args: String, effect: Effect) {
        self.queue.push_back(Command {
            action,
            args,
            effect,
        });
    }

    fn set_fov(&mut self, degrees: i32) {
        self.fov = degrees.clamp(*FOV_RANGE.start(), *FOV_RANGE.end());
        self.control("fov", self.fov.to_string());
    }

    fn control(&mut self, action: &'static str, args: impl Into<String>) {
        let args = args.into();
        if let Some(command) = self
            .queue
            .iter_mut()
            .find(|command| command.action == action && matches!(command.effect, Effect::None))
        {
            command.args = args;
        } else {
            self.enqueue(action, args, Effect::None);
        }
    }

    fn check_mesh(&mut self) -> bool {
        if valid_object(self.mesh.trim()) {
            true
        } else {
            self.notice = "Enter a full Unreal object path for the outfit.".into();
            false
        }
    }

    fn apply_mesh(&mut self) {
        if self.paused || !self.installed || self.busy() || !self.check_mesh() {
            return;
        }
        if self.active && self.character == self.active_character {
            self.clear_pose_editor();
            self.control("model", self.mesh.trim().to_owned());
        } else {
            self.open_outfit();
        }
    }

    fn open_outfit(&mut self) {
        self.auto_outfit = false;
        self.active_character = self.character;
        self.finish_seek();
        self.enqueue("outfit", self.mesh.trim().to_owned(), Effect::Outfit);
    }

    fn seek(&mut self, value: u32) {
        if self.session.is_some() && !self.busy() {
            self.clear_pose_editor();
            self.playing = false;
            self.position = value.min(self.duration);
            self.seek_pending = true;
            self.scrub_at = Some(Instant::now());
        }
    }

    fn finish_seek(&mut self) {
        if self.scrub_at.take().is_some() && self.session.is_some() {
            self.seek_pending = false;
            self.control("seek", format!("{:.3}", self.position as f64 / 1000.));
        }
    }

    fn close_preview(&mut self) {
        self.auto_outfit = false;
        self.queue.clear();
        self.scrub_at = None;
        self.playing = false;
        self.seek_pending = false;
        if !self.exporting && !self.preparing {
            self.enqueue("end_studio", String::new(), Effect::Close);
        }
    }

    fn stock_outfits(&mut self) {
        let id = IDS[self.character];
        self.outfits.clear();
        if let Some((_, path)) = include_str!("../data/character-meshes.tsv")
            .lines()
            .filter_map(|row| row.split_once('\t'))
            .find(|(owner, _)| *owner == id)
        {
            self.add_outfit(path, "Default outfit");
            self.mesh = path.to_owned();
        } else {
            self.mesh.clear();
        }
        for row in include_str!("../data/stock-outfit-meshes.tsv").lines() {
            let fields: Vec<_> = row.splitn(3, '\t').collect();
            if let [owner, path, label] = fields.as_slice()
                && *owner == id
            {
                let label = if label.starts_with('$') {
                    path.split('/').nth(4).unwrap_or(label)
                } else {
                    label
                };
                self.add_outfit(path, label);
            }
        }
    }

    fn add_outfit(&mut self, path: &str, label: &str) {
        if valid_object(path) && !self.outfits.iter().any(|outfit| outfit.path == path) {
            self.outfits.push(Outfit {
                path: path.into(),
                label: label.into(),
            });
        }
    }

    fn discover(&mut self) -> Task<Message> {
        let desktop = self.desktop.clone();
        let index = self.character;
        let id = IDS[index];
        if id.is_empty() {
            return Task::none();
        }
        self.discover_jobs += 1;

        desktop::worker(
            move || JobResult::Meshes(index, desktop.meshes(id, CHARACTERS[index])),
            Message::Job,
        )
    }

    fn refresh_poses(&mut self) {
        let character = IDS[self.character];
        self.poses = if self.saved_folder.is_absolute() {
            desktop::saved_poses(&self.saved_folder, character)
        } else {
            Vec::new()
        };
        if !self.legacy_pose_folders.is_empty() {
            for folder in &self.legacy_pose_folders {
                self.poses.extend(desktop::saved_poses(folder, character));
            }
            self.poses
                .sort_by_cached_key(|pose| pose.name.to_lowercase());
        }
        if let Some(selected) = &self.selected_pose {
            self.selected_pose = self
                .poses
                .iter()
                .find(|pose| pose.path == selected.path)
                .cloned();
        }
    }

    fn finish_pose_save(&mut self, target: PathBuf, thumbnail: bool) {
        self.notice = format!("Saved {}", target.display());
        self.refresh_poses();
        if thumbnail && self.closing.is_none() {
            let aspect = self
                .geometry
                .as_deref()
                .and_then(|geometry| {
                    let mut fields = geometry.split(',');
                    let width = fields.next()?.parse::<f32>().ok()?;
                    let height = fields.next()?.parse::<f32>().ok()?;
                    (width > 0. && height > 0.).then_some(width / height)
                })
                .filter(|aspect| aspect.is_finite())
                .unwrap_or(16. / 9.)
                .clamp(0.25, 4.);
            let width = (320. * aspect.min(1.)).round() as u32;
            let height = (320. / aspect.max(1.)).round() as u32;
            self.enqueue(
                "pose_thumbnail",
                format!("{width},{height}"),
                Effect::PoseThumbnail(target),
            );
        }
    }

    fn set_saved_folder(&mut self, path: PathBuf) {
        if path.is_absolute() && path.is_dir() {
            self.legacy_pose_folders.clear();
        }
        self.saved_folder = path;
        self.refresh_poses();
    }

    fn finish_job(&mut self, job: JobResult) {
        match &job {
            JobResult::Meshes(..) => self.discover_jobs = self.discover_jobs.saturating_sub(1),
            JobResult::Folder(..) => self.folder_jobs = self.folder_jobs.saturating_sub(1),
            _ => {}
        }
        match job {
            JobResult::Scene { mesh, data } => {
                self.preparing = false;
                if self.closing.is_some() {
                    self.close_preview();
                } else {
                    match data {
                        Ok(manifest) if !manifest.is_empty() => {
                            self.active_character = self.character;
                            self.enqueue("scene", mesh, Effect::Scene(manifest));
                        }
                        Ok(_) => {
                            self.notice = "The scene timing reader produced no manifest.".into()
                        }
                        Err(error) => self.notice = error,
                    }
                }
            }
            JobResult::Meshes(index, Ok(data)) if index == self.character => {
                for (path, label) in data.lines().filter_map(|line| line.split_once('\t')) {
                    match path {
                        "@game" if self.installed && !self.closing.is_some() => {
                            self.control("catalog", IDS[self.character])
                        }
                        _ => self.add_outfit(path, label),
                    }
                }
            }
            JobResult::Meshes(index, Err(error)) if index == self.character => self.notice = error,
            JobResult::Folder(folder, Some(path)) => match folder {
                Folder::Saved => self.set_saved_folder(path),
                Folder::Pose => self.pose_folder = path,
                Folder::Screenshot => self.screenshot_folder = path,
            },
            JobResult::Export(id, result) => {
                self.exporting = false;
                self.notice = result
                    .map(|path| format!("Saved {path}"))
                    .unwrap_or_else(|error| error);
                self.enqueue("screenshot_done", id, Effect::None);
            }
            _ => {}
        }
    }

    fn update_frame(&mut self) {
        let mode = if self.active && self.show_frame {
            if self.portrait { "portrait" } else { "full" }
        } else {
            "off"
        };
        if mode != self.frame_mode
            && let Some(frame) = &self.frame
        {
            frame.mode(mode);
            self.frame_mode = mode;
        }
    }

    pub fn size_presets(&self) -> Vec<String> {
        if self.shop_portrait {
            return vec!["512 × 512".into()];
        }
        let mut choices = vec!["Automatic".into(), "Capture default".into()];
        if let Some(geometry) = &self.geometry {
            let values: Vec<_> = geometry
                .split(',')
                .filter_map(|field| field.parse::<u32>().ok())
                .collect();
            if let [width, height, _, _, crop] = values.as_slice() {
                if self.portrait {
                    for size in [512, 1024, 2048, 4096] {
                        if size <= crop * self.scale {
                            choices.push(format!("{size} × {size}"));
                        }
                    }
                } else if *height > 0 {
                    for size in [720, 1080, 1440, 2160] {
                        let candidate = u64::from(*width) * u64::from(size);
                        if size <= height * self.scale && candidate % u64::from(*height) == 0 {
                            choices.push(format!("{} × {size}", candidate / u64::from(*height)));
                        }
                    }
                }
            }
        } else if self.portrait {
            choices.push("1024 × 1024".into());
        }
        choices
    }

    fn screenshot(&mut self) -> Result<(), String> {
        if !self.screenshot_folder.is_absolute() {
            return Err("Enter a full path for the screenshot output folder.".into());
        }
        let geometry = self
            .frame
            .as_ref()
            .and_then(Frame::geometry)
            .ok_or("Rebirth viewport size is unavailable.")?;
        let dimensions: Vec<_> = geometry
            .split(',')
            .filter_map(|v| v.parse::<u32>().ok())
            .collect();
        let [w, h, _, _, crop] = dimensions[..] else {
            return Err("Invalid Rebirth viewport size.".into());
        };
        let (x, y) = if self.portrait { (crop, crop) } else { (w, h) };
        let (width, height) = if self.shop_portrait {
            output_size("512 × 512", x, y, self.scale, true)?
        } else {
            output_size(&self.output_size, x, y, self.scale, self.portrait)?
        };
        let transparent = self.transparent || self.shop_portrait;
        if transparent && (w * self.scale > 16384 || h * self.scale > 16384) {
            return Err("Choose a lower screenshot multiplier for the depth pass.".into());
        }
        self.finish_seek();
        let mode = if self.portrait { "portrait" } else { "full" };
        let framing = format!("{mode} {} {geometry}", IDS[self.active_character]);
        if framing != self.framing {
            self.framing = framing.clone();
            self.control("framing", framing);
        }
        fs::create_dir_all(&self.screenshot_folder).map_err(|error| error.to_string())?;
        let capture = Capture {
            folder: self.screenshot_folder.clone(),
            name: format!(
                "{}{}",
                CHARACTERS[self.active_character].replace(' ', "-"),
                if self.shop_portrait { "-shop" } else { "" }
            ),
            width,
            height,
            portrait: self.portrait,
            transparent,
            shop: self.shop_portrait,
            max: self.max_quality,
            started: 0,
        };
        let flags = format!(
            "{}{}",
            self.scale,
            if self.max_quality { ":max" } else { "" }
        );
        let viewport = if self.shop_portrait {
            format!("{w},{h}:silhouette")
        } else if transparent {
            format!("{w},{h}")
        } else {
            "color".into()
        };
        self.playing = false;
        self.enqueue(
            "screenshot",
            format!("{flags} {viewport}"),
            Effect::Screenshot(capture),
        );
        Ok(())
    }

    fn tick(&mut self) -> Task<Message> {
        if let (Some(id), Some(started)) = (self.closing, self.close_started)
            && started.elapsed() >= Duration::from_secs(8)
        {
            if let Some(request) = &self.request {
                self.bridge.withdraw(&request.id);
            }
            self.lease = None;
            return window::close(id);
        }
        if self.auto_outfit
            && !self.busy()
            && self
                .last_outfit_probe
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            self.last_outfit_probe = Some(Instant::now());
            if desktop::game_running() && self.check_mesh() {
                self.open_outfit();
            }
        }
        if self.active && self.last_geometry_read.elapsed() >= Duration::from_millis(160) {
            self.geometry = self.frame.as_ref().and_then(Frame::geometry);
            self.last_geometry_read = Instant::now();
        }
        if let Some(request) = &self.request {
            let result = self.bridge.reply(&request.id).or_else(|| {
                let timeout = if request.command.action == "play" {
                    60
                } else {
                    12
                };
                (request.sent.elapsed() >= Duration::from_secs(timeout)).then(|| {
                    self.bridge.withdraw(&request.id);
                    Err("Rebirth did not respond. Check the game and UE4SS log.".into())
                })
            });
            if let Some(result) = result {
                let request = self.request.take().unwrap();
                return self.receive(request, result);
            }
            return Task::none();
        }
        if self.exporting {
            return Task::none();
        }
        if self.closing.is_some()
            && !self.preparing
            && !self.queue.iter().any(|c| c.action == "end_studio")
        {
            self.enqueue("end_studio", String::new(), Effect::Close);
        }
        if self
            .scrub_at
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(120))
        {
            self.finish_seek();
        }
        if self.seek_pending
            && self.closing.is_none()
            && let Some(id) = &self.session
        {
            match self.bridge.seek(id, self.position) {
                Ok(()) => {
                    self.seek_pending = false;
                }
                Err(error) if matches!(error.raw_os_error(), Some(5 | 32)) => {}
                Err(error) => {
                    self.seek_pending = false;
                    self.notice = error.to_string();
                }
            }
        }
        if self.queue.is_empty()
            && self.layout.editing_pose()
            && self.editor_supported
            && self.active
            && self.in_shot
            && !self.paused
            && !self.busy()
            && !self.seek_pending
            && self.scrub_at.is_none()
            && self.pose_editor.is_none()
            && !self.editor_sample_attempted
        {
            self.editor_sample_attempted = true;
            self.playing = false;
            self.enqueue("editor_sample", String::new(), Effect::EditorSample);
        }
        if self.queue.is_empty() && self.active {
            if let Some(geometry) = &self.geometry {
                let mode = if self.portrait { "portrait" } else { "full" };
                let framing = format!("{mode} {} {geometry}", IDS[self.active_character]);
                if self.framing != framing {
                    self.framing = framing.clone();
                    self.control("framing", framing);
                }
            }
            if self.queue.is_empty()
                && self.playing
                && self.last_status.elapsed() >= Duration::from_millis(220)
            {
                self.control("status", "");
            }
        }
        if let Some(mut command) = self.queue.pop_front() {
            let mut owned = command.action != "catalog";
            if owned && !self.bridge_ready {
                self.queue.push_front(command);
                command = Command {
                    action: "catalog",
                    args: "@studio".into(),
                    effect: Effect::CheckBridge,
                };
                owned = false;
            }
            if owned && !self.lease.as_ref().is_some_and(Lease::exists) {
                match Lease::start(self.bridge.folder()) {
                    Ok(lease) => self.lease = Some(lease),
                    Err(error) => {
                        self.notice =
                            format!("Could not start the rePoser cleanup watchdog. {error}");
                        if let Some(id) = self.closing.take() {
                            return window::close(id);
                        }
                        return Task::none();
                    }
                }
            }
            let owner = if owned { self.lease.as_ref() } else { None };
            let wire = format!("{} {}", command.action, command.args)
                .trim_end()
                .to_owned();
            if let Effect::Screenshot(capture) = &mut command.effect {
                capture.started = desktop::now_ms();
            }
            match self
                .bridge
                .send_with(&wire, owner, |folder, id| match &command.effect {
                    Effect::Scene(manifest) if !manifest.is_empty() => {
                        fs::write(folder.join(format!("studio-scene-{id}.tsv")), manifest)?;
                        Ok(format!(" {id}"))
                    }
                    Effect::Saved(path) => {
                        desktop::stage_pose(path, &folder.join(format!("studio-pose-{id}.tsv")))?;
                        Ok(format!(" {id}"))
                    }
                    Effect::EditorPreview(snapshot) => {
                        fs::write(folder.join(format!("studio-pose-{id}.tsv")), snapshot)?;
                        Ok(format!(" {id}"))
                    }
                    Effect::EditorSample => Ok(format!(" {id}")),
                    Effect::Save(..) => Ok(format!(" studio-{id}")),
                    Effect::PoseThumbnail(_) => Ok(format!(" {id}")),
                    Effect::Screenshot(_) => Ok(format!(" {id}")),
                    _ => Ok(String::new()),
                }) {
                Ok(id) => {
                    self.blocked_since = None;
                    if matches!(
                        command.effect,
                        Effect::Scene(_) | Effect::Saved(_) | Effect::Outfit
                    ) {
                        self.preview_may_exist = true;
                        self.notice = "Loading preview in Rebirth…".into();
                    }
                    self.request = Some(Request {
                        id,
                        command,
                        sent: Instant::now(),
                    });
                }
                Err(error)
                    if busy_mailbox(&error)
                        && self
                            .blocked_since
                            .get_or_insert_with(Instant::now)
                            .elapsed()
                            < Duration::from_secs(12) =>
                {
                    self.queue.push_front(command)
                }
                Err(error) => {
                    self.blocked_since = None;
                    self.notice = if let Effect::PoseThumbnail(target) = command.effect {
                        format!(
                            "Saved {}. Could not request a thumbnail. {error}",
                            target.display()
                        )
                    } else {
                        format!("Could not send the command to Rebirth. {error}")
                    };
                    if let Some(id) = self.closing.take() {
                        return window::close(id);
                    }
                }
            }
        }
        Task::none()
    }

    fn receive(&mut self, request: Request, result: Result<String, String>) -> Task<Message> {
        let Request { id, command, .. } = request;
        let detail = match result {
            Ok(detail) => detail,
            Err(error) => {
                self.notice = error;
                self.playing = false;
                match command.effect {
                    Effect::CheckBridge => {
                        self.queue.clear();
                        if self.notice.contains("Select a character") {
                            self.notice =
                                "Restart Rebirth to load the updated rePoser bridge.".into();
                        }
                        if let Some(id) = self.closing.take() {
                            return window::close(id);
                        }
                    }
                    Effect::Outfit => {
                        let waiting = [
                            "Load a playable save first",
                            "No player pawn or cinematic camera",
                            "Player controller unavailable",
                            "Could not identify the original view target",
                            "The player world is unavailable",
                        ]
                        .iter()
                        .any(|message| self.notice.contains(message));
                        self.reset_preview();
                        self.auto_outfit = waiting && self.closing.is_none();
                        if self.auto_outfit {
                            self.notice = "Waiting for Rebirth to finish loading…".into();
                        }
                    }
                    Effect::Scene(_) | Effect::Saved(_) | Effect::EditorPreview(_) => {
                        self.reset_preview()
                    }
                    Effect::Screenshot(_) => self.control("screenshot_done", id),
                    Effect::PoseThumbnail(target) => {
                        let _ = fs::remove_file(
                            self.bridge
                                .folder()
                                .join(format!("studio-thumbnail-{id}.png")),
                        );
                        self.notice = format!(
                            "Saved {}. Thumbnail capture failed. {}",
                            target.display(),
                            self.notice
                        );
                    }
                    Effect::Close => {
                        self.reset_preview();
                        if let Some(window) = self.closing.take() {
                            return window::close(window);
                        }
                    }
                    _ => {}
                }
                return Task::none();
            }
        };
        match command.effect {
            Effect::CheckBridge => {
                self.bridge_ready = detail.lines().any(|line| line == "lighting_presets_v2");
                self.editor_supported = detail.lines().any(|line| line == "pose_editor_v2");
                if !self.bridge_ready {
                    self.queue.clear();
                    self.notice = "Restart Rebirth to load the updated rePoser bridge.".into();
                    if let Some(id) = self.closing.take() {
                        return window::close(id);
                    }
                }
            }
            Effect::Scene(_) | Effect::Saved(_) | Effect::Outfit => {
                self.clear_pose_editor();
                self.active = true;
                self.in_shot = true;
                self.is_scene = command.action == "scene";
                self.session = (command.action == "scene").then_some(id);
                self.duration = 0;
                self.position = 0;
                self.original = None;
                self.jumps.clear();
                self.full_scene = false;
                self.playing = false;
                self.axes = [0; 6];
                self.camera_look = [0.; 2];
                self.camera_remainder = [0.; 6];
                self.axis_text = self.slider_axes().map(|value| value.to_string());
                self.framing.clear();
                self.read_time(&detail);
                self.notice = match command.action {
                    "saved_pose" => detail,
                    "outfit" => format!("{} model ready.", CHARACTERS[self.active_character]),
                    _ => "Preview ready.".into(),
                };
                if self.frame.is_none() {
                    self.frame = self.desktop.frame().ok();
                }
                self.update_frame();
                if self.closing.is_some()
                    || self
                        .queue
                        .iter()
                        .any(|queued| queued.action == "end_studio")
                {
                    return Task::none();
                }
                self.control(
                    "placement",
                    if self.world_placement {
                        "world"
                    } else {
                        "stage"
                    },
                );
                self.control(
                    "model_transform",
                    self.model_axes.map(|value| value.to_string()).join(","),
                );
                self.control("fov", self.fov.to_string());
                if self.hide_party {
                    self.control("hide_party", "on");
                }
                self.control("tracking", TRACKING_KEYS[self.tracking]);
                self.control("lighting", LIGHTING_KEYS[self.lighting]);
                self.control("physics", on_off(self.physics));
                self.control("wind", on_off(self.wind));
            }
            Effect::Save(target, thumbnail) => {
                if let Some(time) = detail.lines().nth(1) {
                    self.read_time(time);
                }
                let source = self.bridge.folder().join(format!("pose-studio-{id}.tsv"));
                match desktop::export_pose(&source, &target) {
                    Ok(()) => self.finish_pose_save(target, thumbnail),
                    Err(error) => self.notice = format!("Could not save pose. {error}"),
                }
            }
            Effect::PoseThumbnail(target) => {
                let source = self
                    .bridge
                    .folder()
                    .join(format!("studio-thumbnail-{id}.png"));
                match crate::capture::save_pose_thumbnail(&source, &target) {
                    Ok(()) => {
                        self.refresh_poses();
                        self.notice = format!("Saved {} with thumbnail.", target.display());
                    }
                    Err(error) => {
                        self.notice = format!(
                            "Saved {}. Could not save the thumbnail. {error}",
                            target.display()
                        );
                    }
                }
            }
            Effect::EditorSample => {
                let path = self.bridge.folder().join(format!("studio-pose-{id}.tsv"));
                let snapshot = fs::read_to_string(&path);
                let _ = fs::remove_file(path);
                let mut lines = detail.lines();
                let mesh = lines.next().filter(|mesh| valid_object(mesh));
                if let Some(time) = lines.next() {
                    self.read_time(time);
                }
                self.notice = match snapshot.and_then(|snapshot| {
                    let mesh =
                        mesh.ok_or_else(|| io::Error::other("Preview mesh is unavailable"))?;
                    PoseEditor::parse(mesh.to_owned(), &snapshot)
                }) {
                    Ok(editor) => {
                        let count = editor.bones.len();
                        self.pose_editor = Some(editor);
                        format!("Loaded {count} bones into the Pose Editor.")
                    }
                    Err(error) => format!("Could not read preview bones. {error}"),
                };
            }
            Effect::EditorPreview(_) => {
                self.editor_applied = true;
                if detail == "updated" {
                    return Task::none();
                }
                self.is_scene = false;
                self.session = None;
                self.duration = 0;
                self.position = 0;
                self.original = None;
                self.jumps.clear();
                self.full_scene = false;
                self.playing = false;
                self.in_shot = true;
                self.selected_pose = None;
                self.notice = "Edited pose applied to the preview.".into();
                self.control(
                    "placement",
                    if self.world_placement {
                        "world"
                    } else {
                        "stage"
                    },
                );
                if self.hide_party {
                    self.control("hide_party", "on");
                }
                self.control("tracking", TRACKING_KEYS[self.tracking]);
                self.update_frame();
            }
            Effect::Screenshot(capture) => {
                self.read_time(&detail);
                self.exporting = true;
                self.notice = "Waiting for Rebirth to finish the screenshot…".into();
                let desktop = self.desktop.clone();
                return desktop::worker(
                    move || {
                        let result = desktop.export(&id, &capture);
                        JobResult::Export(id, result)
                    },
                    Message::Job,
                );
            }
            Effect::Close => {
                self.reset_preview();
                self.notice = if self.paused {
                    "rePoser paused."
                } else {
                    "Preview closed."
                }
                .into();
                if let Some(window) = self.closing.take() {
                    return window::close(window);
                }
            }
            Effect::None => match command.action {
                "physics" if !detail.is_empty() => self.notice = detail,
                "catalog" if command.args == IDS[self.character] => {
                    for line in detail.lines() {
                        let fields: Vec<_> = line.splitn(3, '\t').collect();
                        if let ["SkeletalMesh", path, label] = fields.as_slice() {
                            self.add_outfit(path, label);
                        }
                    }
                }
                "timeline" => {
                    self.full_scene = command.args == "full";
                    self.read_time(&detail);
                }
                "status" | "play" | "pause" | "seek" | "model" => {
                    self.last_status = Instant::now();
                    if command.action == "play" {
                        self.playing = true;
                    }
                    if command.action == "pause" {
                        self.playing = false;
                    }
                    if self.scrub_at.is_none()
                        && !self.seek_pending
                        && !self.queue.iter().any(|c| c.action == "seek")
                    {
                        self.read_time(&detail);
                    }
                }
                _ => {}
            },
        }
        Task::none()
    }

    fn camera_input(&mut self, input: super::camera_keys::Input) {
        use super::camera_keys::{Input, binding};
        match input {
            Input::ReleaseKeys => self.camera_keys_held = 0,
            Input::Cancel => {
                self.camera_keys_held = 0;
                self.keyboard_camera = false;
            }
            Input::Key(code, down) => {
                let Some((_, _, bit)) = binding(code) else {
                    return;
                };
                if down && self.keyboard_camera && self.active && self.in_shot && !self.busy() {
                    self.camera_keys_held |= bit;
                } else if !down {
                    self.camera_keys_held &= !bit;
                }
            }
        }
    }

    pub fn slider_axes(&self) -> [i32; 6] {
        if self.model_sliders {
            self.model_axes
        } else {
            self.axes
        }
    }

    pub fn view_axis_limit(&self, index: usize) -> i32 {
        if self.model_sliders {
            AXIS_LIMITS[index]
        } else {
            CAMERA_AXIS_LIMITS[index]
        }
    }

    fn set_view_axis(&mut self, index: usize, value: i32) {
        let limit = self.view_axis_limit(index);
        let value = value.clamp(-limit, limit);
        if self.model_sliders {
            self.model_axes[index] = value;
            self.control(
                "model_transform",
                self.model_axes.map(|value| value.to_string()).join(","),
            );
        } else {
            self.axes[index] = value;
            self.send_camera_view();
        }
    }

    fn send_camera_view(&mut self) {
        let axes = self.axes.map(|value| value.to_string()).join(",");
        let [yaw, pitch] = self.camera_look;
        self.control("view", format!("{axes},{yaw:.0},{pitch:.0}"));
    }

    fn move_camera(&mut self) {
        if !self.keyboard_camera || !self.active || !self.in_shot || self.busy() {
            self.camera_keys_held = 0;
            return;
        }
        let keyboard = super::camera_keys::movement(self.camera_keys_held);
        let (controller, look) = super::camera_keys::controller();
        self.apply_camera_motion(
            std::array::from_fn(|i| f64::from(keyboard[i]) + controller[i]),
            look,
        );
    }

    fn apply_camera_motion(&mut self, motion: [f64; 6], look: [f64; 2]) {
        if !self.active || !self.in_shot || self.busy() {
            return;
        }
        let previous = self.axes;
        let previous_look = self.camera_look.map(f64::round);
        self.camera_look[0] = (self.camera_look[0] + look[0] + 180.).rem_euclid(360.) - 180.;
        self.camera_look[1] = (self.camera_look[1] + look[1]).clamp(-85., 85.);
        for (index, step) in motion.into_iter().enumerate() {
            if step == 0. {
                continue;
            }
            self.camera_remainder[index] += step;
            let whole = self.camera_remainder[index].trunc() as i32;
            self.camera_remainder[index] -= f64::from(whole);
            let limit = CAMERA_AXIS_LIMITS[index];
            self.axes[index] = (self.axes[index] + whole).clamp(-limit, limit);
            if !self.model_sliders && self.axes[index] != previous[index] {
                self.axis_text[index] = self.axes[index].to_string();
            }
        }
        if self.axes != previous || self.camera_look.map(f64::round) != previous_look {
            self.send_camera_view();
        }
    }

    fn clear_pose_editor(&mut self) {
        self.pose_editor = None;
        self.editor_applied = false;
        self.editor_sample_attempted = false;
    }

    fn reset_preview(&mut self) {
        self.clear_pose_editor();
        self.camera_keys_held = 0;
        self.keyboard_camera = false;
        self.model_axes = [0; 6];
        self.queue.clear();
        self.scrub_at = None;
        self.active = false;
        self.is_scene = false;
        self.playing = false;
        self.preview_may_exist = false;
        self.session = None;
        self.seek_pending = false;
        self.duration = 0;
        self.position = 0;
        self.original = None;
        self.jumps.clear();
        self.axes = [0; 6];
        self.camera_look = [0.; 2];
        self.camera_remainder = [0.; 6];
        self.axis_text = std::array::from_fn(|_| "0".into());
        self.update_frame();
        self.frame = None;
        self.geometry = None;
    }

    pub fn progress_phase(&self) -> u16 {
        (self
            .animation_frame
            .saturating_duration_since(self.started_at)
            .as_millis()
            * 3000
            / 1688
            % 3000) as u16
    }

    pub fn displayed_position(&self) -> u32 {
        if !self.playing || self.scrub_at.is_some() || self.seek_pending {
            return self.position;
        }
        let elapsed = self
            .animation_frame
            .saturating_duration_since(self.position_sampled_at);
        self.position
            .saturating_add(elapsed.as_millis().min(400) as u32)
            .min(self.duration)
    }

    fn read_time(&mut self, detail: &str) {
        let fields: Vec<_> = detail.lines().next().unwrap_or("").split('\t').collect();
        if let [position, duration, rest @ ..] = fields.as_slice()
            && let (Some(position), Some(duration)) = (millis(position), millis(duration))
        {
            self.position = position.min(duration);
            self.position_sampled_at = Instant::now();
            self.duration = duration;
            self.in_shot = rest.first().is_none_or(|shot| !shot.is_empty());
            self.original = rest.get(1).and_then(|value| millis(value));
            self.jumps = rest
                .get(2)
                .into_iter()
                .flat_map(|values| values.split(','))
                .filter_map(millis)
                .collect();
            if duration.saturating_sub(position) <= 2 {
                self.playing = false;
            }
        }
    }
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}
fn millis(value: &str) -> Option<u32> {
    let ms = value.parse::<f64>().ok()? * 1000.;
    (0.0..=u32::MAX as f64)
        .contains(&ms)
        .then(|| ms.floor() as u32)
}
fn busy_mailbox(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(80 | 183 | 32))
}

fn output_size(
    value: &str,
    width: u32,
    height: u32,
    scale: u32,
    portrait: bool,
) -> Result<(u32, u32), String> {
    let (max_w, max_h) = (width * scale, height * scale);
    if value == "Capture default" {
        return Ok((max_w, max_h));
    }
    if value == "Automatic" {
        return Ok(if portrait && max_w >= 1024 {
            (1024, 1024)
        } else {
            (max_w, max_h)
        });
    }
    let parse = || {
        let (w, h) = value.split_once(['x', 'X', '×'])?;
        Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
    };
    let (w, h) = parse().ok_or("Choose a valid size preset.")?;
    if w == 0 || h == 0 || w > max_w || h > max_h {
        return Err(format!(
            "Output must fit within the {max_w} × {max_h} capture."
        ));
    }
    if u64::from(w) * u64::from(height) != u64::from(h) * u64::from(width) {
        return Err(if portrait {
            "Portrait output must be square."
        } else {
            "Output must match the game viewport aspect ratio."
        }
        .into());
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_sizes_validate_scale_and_aspect_ratio() {
        assert_eq!(
            output_size("Automatic", 1024, 1024, 2, true).unwrap(),
            (1024, 1024)
        );
        assert!(output_size("2048x2048", 1024, 1024, 1, true).is_err());
        assert_eq!(
            output_size("1920 × 1080", 2560, 1440, 1, false).unwrap(),
            (1920, 1080)
        );
        assert!(output_size("1000x1000", 2560, 1440, 2, false).is_err());
    }
}
