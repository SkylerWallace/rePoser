use super::{
    Message,
    bridge::{Bridge, Lease},
    capture::Capture,
    desktop::{self, Desktop, Frame, SavedPose},
    layout::{Layout, LayoutMessage},
    pose_editor::PoseEditor,
    pose_menu::{DialogState, Message as PoseAction, PoseMenu},
    valid_object,
};
use iced::{Element, Subscription, Task, window};
use std::{
    collections::{BTreeMap, VecDeque},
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
/// The bridge returns this while the field is handed back after a cutscene.
const UNLOADING: &str = "still unloading";
const TRACKING_KEYS: [&str; 4] = ["fixed", "face", "chest", "face_chest"];
pub const DEFAULT_TRACKING: usize = 3;

use crate::{
    lighting::{self, Edit as LightingEdit, Preset as LightingPreset},
    outfits::{Choices, Outfit},
};

#[derive(Debug, Clone, Copy)]
pub enum Folder {
    Pose,
    Screenshot,
}

#[derive(Debug, Clone)]
pub enum SavedNavigation {
    Open(PathBuf),
    Submit,
    Back,
    Forward,
    Up,
    Refresh,
}

impl SavedNavigation {
    fn navigate(
        self,
        folder: &mut PathBuf,
        draft: &mut PathBuf,
        back: &mut Vec<PathBuf>,
        forward: &mut Vec<PathBuf>,
        is_folder: impl FnOnce(&std::path::Path) -> bool,
    ) -> Result<bool, PathBuf> {
        let target = match &self {
            Self::Open(path) => Some(path.clone()),
            Self::Submit => Some(PathBuf::from(
                draft.to_string_lossy().trim().trim_matches('"'),
            )),
            Self::Back => back.last().cloned(),
            Self::Forward => forward.last().cloned(),
            Self::Up => folder.parent().map(std::path::Path::to_path_buf),
            Self::Refresh => return Ok(false),
        };
        let Some(target) = target else {
            return Ok(false);
        };
        if !target.is_absolute() || !is_folder(&target) {
            return Err(target);
        }
        let changed = *folder != target;
        if changed {
            let previous = std::mem::replace(folder, target);
            match self {
                Self::Back => {
                    back.pop();
                    forward.push(previous);
                }
                Self::Forward => {
                    forward.pop();
                    back.push(previous);
                }
                _ => {
                    back.push(previous);
                    forward.clear();
                }
            }
        }
        *draft = folder.clone();
        Ok(changed)
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Character(usize),
    AddCharacterTab,
    SelectCharacterTab(u64),
    CloseCharacterTab(u64),
    Outfit(crate::outfits::OutfitRow),
    OutfitVariant(String),
    OutfitOption(String, usize),
    ToggleOutfitOptions,
    CloseOutfitOptions,
    ApplyMesh,
    Discover,
    SelectScene(&'static str),
    SelectCutscene(&'static str),
    PlayCutscene(&'static str),
    AttachCutscene,
    ReleaseCutscene,
    SelectCast(&'static str),
    SelectGameplay(&'static str),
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
    HideTitleMenu(bool),
    WorldPlacement(bool),
    Physics(bool),
    SavedSearch(String),
    SavedFolder(String),
    NavigateSaved(SavedNavigation),
    SelectSavedDirectory(PathBuf),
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
    EditLighting(LightingEdit),
    Scale(u32),
    MaxQuality(bool),
    Size(String),
    ShowFrame(bool),
    Transparent(bool),
    ShopPortrait,
    Screenshot,
    ChooseBlender,
    OpenBlenderDialog,
    CloseBlenderDialog,
    BlenderPortrait(crate::blender::Output),
}

#[derive(Debug, Clone)]
pub enum JobResult {
    Scene {
        mesh: String,
        data: Result<String, String>,
    },
    Meshes(usize, Result<(bool, Vec<Outfit>), String>),
    Folder(Folder, Option<PathBuf>),
    Export(String, Option<PathBuf>, Result<String, String>),
    BlenderExecutable(Option<PathBuf>),
    BlenderPortrait(Result<crate::blender::PortraitResult, String>),
}

enum Effect {
    None,
    Scene(String),
    Cutscene,
    Gameplay,
    Outfit,
    CharacterTab {
        target: u64,
        added: Option<usize>,
        removed: Option<u64>,
    },
    BackgroundCharacter,
    CheckBridge,
    Saved(PathBuf, bool),
    EditorSample,
    BlenderSample(crate::blender::Portrait),
    EditorPreview(String),
    Save(PathBuf, bool),
    Screenshot(Capture, Option<PathBuf>),
    Close,
}

impl Effect {
    fn thumbnail_target(&self) -> Option<&std::path::Path> {
        match self {
            Self::Saved(path, true) | Self::Screenshot(_, Some(path)) => Some(path),
            _ => None,
        }
    }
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

struct ThumbnailBatch {
    pending: VecDeque<SavedPose>,
    mesh: String,
    total: usize,
    saved: usize,
    first_error: Option<String>,
}

struct CharacterTab {
    id: u64,
    parked: Option<CharacterPreview>,
}

struct CharacterPreview {
    character: usize,
    mesh: String,
    outfits: Vec<Outfit>,
    outfit_choices: Choices,
    model_axes: [i32; 6],
    timeline: CharacterTimeline,
    selected_pose: Option<SavedPose>,
    pose_editor: Option<PoseEditor>,
    editor_applied: bool,
    editor_sample_attempted: bool,
}

#[derive(Default)]
struct CharacterTimeline {
    scene: &'static str,
    session: Option<String>,
    is_scene: bool,
    in_shot: bool,
    duration: u32,
    position: u32,
    original: Option<u32>,
    jumps: Vec<u32>,
    full_scene: bool,
}

pub struct Studio {
    bridge: Bridge,
    bridge_ready: bool,
    title_menu_supported: bool,
    character_tabs_supported: bool,
    character_tabs: Vec<CharacterTab>,
    selected_character_tab: u64,
    next_character_tab: u64,
    restore_character_group: bool,
    pub hide_title_menu: bool,
    title_menu_renewal: Instant,
    pending_thumbnail: Option<(PathBuf, Option<Instant>)>,
    thumbnail_batch: Option<ThumbnailBatch>,
    updated_thumbnails: BTreeMap<PathBuf, iced::widget::image::Handle>,
    pub editor_supported: bool,
    blender_sample_supported: bool,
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
    confirm_delete: bool,
    pub installed: bool,
    pub character: usize,
    active_character: usize,
    pub mesh: String,
    pub outfits: Vec<Outfit>,
    pub outfit_options_open: bool,
    outfit_options_supported: bool,
    blood_options_supported: bool,
    stock_appearance_options_supported: bool,
    outfit_choices: Choices,
    pub active: bool,
    pub is_scene: bool,
    pub in_shot: bool,
    pub duration: u32,
    pub position: u32,
    pub original: Option<u32>,
    pub jumps: Vec<u32>,
    pub cutscene: bool,
    next_cutscene: Option<(&'static str, String)>,
    cutscene_retry: Option<(String, Instant)>,
    cutscene_deadline: Instant,
    cutscene_problem: Option<String>,
    // rePoser started the scene, so ending it can reopen the Studio. A scene
    // the game started keeps going.
    cutscene_started: bool,
    resume_studio: bool,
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
    pub saved_folder: PathBuf,
    pub saved_folder_draft: PathBuf,
    pub saved_directories: Vec<PathBuf>,
    pub saved_back: Vec<PathBuf>,
    pub saved_forward: Vec<PathBuf>,
    pub saved_folder_revision: u64,
    pub saved_selected_directory: Option<PathBuf>,
    pub pose_folder: PathBuf,
    pub screenshot_folder: PathBuf,
    detected_blender: Option<PathBuf>,
    blender_override: PathBuf,
    pub blender_dialog: bool,
    pub blender_working: bool,
    pub poses: Vec<SavedPose>,
    pub selected_pose: Option<SavedPose>,
    pub pose_menu: PoseMenu,
    pub pose_editor: Option<PoseEditor>,
    editor_applied: bool,
    editor_sample_attempted: bool,
    pub saved_search: String,
    pub pose_name: String,
    pub capture_pose_thumbnail: bool,
    pub portrait: bool,
    lighting: usize,
    pub lighting_editor: lighting::Editor,
    manual_lighting_supported: bool,
    pub scale: u32,
    pub max_quality: bool,
    pub output_size: String,
    pub show_frame: bool,
    pub transparent: bool,
    pub shop_portrait: bool,
    pub notice: String,
}

impl Studio {
    pub fn boot(
        desktop: Desktop,
        bridge: Bridge,
        preferences: &crate::settings::Preferences,
    ) -> (Self, Task<Message>) {
        let installed = bridge.installed();
        let folder = bridge.folder().to_owned();
        let output_folder = desktop::documents_folder()
            .map(|documents| documents.join(super::APP_NAME))
            .unwrap_or(folder);
        let pose_folder = output_folder.join("Poses");
        let screenshot_folder = output_folder.join("Screenshots");
        let _ = fs::create_dir_all(&pose_folder);
        let mut studio = Self {
            bridge,
            bridge_ready: false,
            title_menu_supported: false,
            character_tabs_supported: false,
            character_tabs: vec![CharacterTab {
                id: 1,
                parked: None,
            }],
            selected_character_tab: 1,
            next_character_tab: 2,
            restore_character_group: false,
            hide_title_menu: false,
            title_menu_renewal: Instant::now(),
            pending_thumbnail: None,
            thumbnail_batch: None,
            updated_thumbnails: BTreeMap::new(),
            editor_supported: false,
            blender_sample_supported: false,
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
            confirm_delete: preferences.confirm_delete,
            installed,
            character: 2,
            active_character: 2,
            mesh: String::new(),
            outfits: Vec::new(),
            outfit_options_open: false,
            outfit_options_supported: false,
            blood_options_supported: false,
            stock_appearance_options_supported: false,
            outfit_choices: Choices::new(),
            active: false,
            is_scene: false,
            in_shot: true,
            duration: 0,
            position: 0,
            original: None,
            jumps: Vec::new(),
            cutscene: false,
            next_cutscene: None,
            cutscene_retry: None,
            cutscene_deadline: Instant::now(),
            cutscene_problem: None,
            cutscene_started: false,
            resume_studio: false,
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
            saved_folder: pose_folder.clone(),
            saved_folder_draft: pose_folder.clone(),
            saved_directories: Vec::new(),
            saved_back: Vec::new(),
            saved_forward: Vec::new(),
            saved_folder_revision: 0,
            saved_selected_directory: None,
            pose_folder,
            screenshot_folder,
            detected_blender: crate::blender::detect(),
            blender_override: PathBuf::new(),
            blender_dialog: false,
            blender_working: false,
            poses: Vec::new(),
            selected_pose: None,
            pose_menu: PoseMenu::default(),
            pose_editor: None,
            editor_applied: false,
            editor_sample_attempted: false,
            saved_search: String::new(),
            pose_name: String::new(),
            capture_pose_thumbnail: true,
            portrait: true,
            lighting: 0,
            lighting_editor: lighting::Editor::default(),
            manual_lighting_supported: false,
            scale: 2,
            max_quality: false,
            output_size: "Automatic".into(),
            show_frame: true,
            transparent: true,
            shop_portrait: false,
            notice: if installed {
                "Choose a cutscene or saved pose.".into()
            } else {
                "The rePoser native bridge is missing.".into()
            },
        };
        studio.apply_preferences(preferences);
        studio.stock_outfits();
        let task = studio.discover();
        (studio, task)
    }

    pub fn view<'a>(&'a self, settings: &'a crate::settings::Controls) -> Element<'a, Message> {
        self.layout.view(self, settings)
    }

    pub fn apply_preferences(&mut self, p: &crate::settings::Preferences) {
        self.confirm_delete = p.confirm_delete;
        self.layout.apply_preferences(p);
        let output = desktop::documents_folder()
            .map(|documents| documents.join(super::APP_NAME))
            .unwrap_or_else(|_| self.bridge.folder().to_path_buf());
        let default_screenshots = output.join("Screenshots");
        self.screenshot_folder = if p.screenshot_directory.is_empty() {
            default_screenshots
        } else {
            PathBuf::from(&p.screenshot_directory)
        };
        self.blender_override = PathBuf::from(&p.blender_executable);
        self.lighting_editor.directory = if p.lighting_directory.is_empty() {
            output.join("Lighting")
        } else {
            PathBuf::from(&p.lighting_directory)
        };
        self.lighting_editor.directory_text = self.lighting_editor.directory.clone();
        self.lighting_editor.back.clear();
        self.lighting_editor.forward.clear();
        self.reload_lighting_presets();
        let default_poses = output.join("Poses");
        let saved = PathBuf::from(&p.saved_poses_directory);
        self.saved_folder = if saved.is_absolute() && saved.is_dir() {
            saved
        } else {
            default_poses
        };
        self.saved_folder_draft = self.saved_folder.clone();
        self.saved_back.clear();
        self.saved_forward.clear();
        self.saved_search.clear();
        self.pose_menu.selected.clear();
        self.pose_menu.anchor = None;
        self.saved_selected_directory = None;
        self.saved_folder_revision = self.saved_folder_revision.wrapping_add(1);
        self.refresh_saved_folder();
        self.capture_pose_thumbnail = p.capture_pose_thumbnail;
        self.scale = p.upscale;
        self.max_quality = p.max_quality;
        self.transparent = p.remove_background;
        for action in [
            Action::WorldPlacement(p.world_placement),
            Action::Tracking(p.follow),
            Action::Physics(p.physics),
            if p.shop_portrait {
                Action::ShopPortrait
            } else {
                Action::Portrait(p.portrait)
            },
            Action::Lighting(p.lighting),
            Action::ShowFrame(p.show_frame),
        ] {
            let _ = self.action(action);
        }
        if self.lighting_editor.files.contains(&p.lighting_file) {
            self.edit_lighting(LightingEdit::Select(LightingPreset::File(
                p.lighting_file.clone(),
            )));
        }
    }

    pub fn restore_preferences(&mut self, p: &crate::settings::Preferences) {
        self.apply_preferences(p);
        self.notice = "Settings restored to defaults.".into();
    }

    pub fn alternating_rows(&self) -> bool {
        self.layout.alternating_rows
    }

    pub fn set_display_preferences(&mut self, p: &crate::settings::Preferences) {
        self.confirm_delete = p.confirm_delete;
        self.layout.alternating_rows = p.alternating_rows;
    }

    pub fn saved_workspace(&self) -> String {
        self.layout.saved_workspace()
    }

    pub fn reset_workspace(&mut self) {
        self.layout.reset_workspace();
    }

    pub fn record_preferences(&self, p: &mut crate::settings::Preferences, saved_folder: bool) {
        self.layout.record_preferences(p);
        if saved_folder {
            p.saved_poses_directory = self.saved_folder.to_string_lossy().into_owned();
        }
        p.screenshot_directory = self.screenshot_folder.to_string_lossy().into_owned();
        p.blender_executable = self.blender_override.to_string_lossy().into_owned();
        p.world_placement = self.world_placement;
        p.follow = self.tracking;
        p.capture_pose_thumbnail = self.capture_pose_thumbnail;
        p.physics = self.physics;
        p.portrait = self.portrait;
        p.shop_portrait = self.shop_portrait;
        p.lighting = self.lighting;
        p.lighting_directory = self
            .lighting_editor
            .directory
            .to_string_lossy()
            .into_owned();
        p.lighting_file = match &self.lighting_editor.preset {
            Some(LightingPreset::File(filename)) => filename.clone(),
            _ => String::new(),
        };
        p.upscale = self.scale;
        p.max_quality = self.max_quality;
        p.show_frame = self.show_frame;
        p.remove_background = self.transparent;
    }

    pub fn saved_directory(&self) -> &std::path::Path {
        &self.saved_folder
    }

    pub fn settings_error(&mut self, error: std::io::Error) {
        self.notice = format!("Could not save settings. {error}");
    }

    pub fn busy(&self) -> bool {
        self.busy_with(|effect| !matches!(effect, Effect::None))
    }

    pub fn blender_executable(&self) -> Option<&std::path::Path> {
        if self.blender_override.is_file() && self.blender_override.is_absolute() {
            Some(&self.blender_override)
        } else {
            self.detected_blender
                .as_deref()
                .filter(|path| path.is_file())
        }
    }

    pub fn can_export_blender(&self) -> bool {
        self.active && self.in_shot && !self.blender_working && !self.busy()
    }

    pub fn busy_except_pose_updates(&self) -> bool {
        self.busy_with(|effect| !matches!(effect, Effect::None | Effect::EditorPreview(_)))
    }

    fn busy_with(&self, blocking: impl Fn(&Effect) -> bool) -> bool {
        self.preparing
            || self.exporting
            || self.pending_thumbnail.is_some()
            || self.thumbnail_batch.is_some()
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

    pub fn pose_favorite_label(&self) -> &'static str {
        if self
            .pose_menu
            .selected
            .iter()
            .all(|path| self.layout.pose_is_favorite(path))
        {
            "Remove favorite"
        } else {
            "Favorite"
        }
    }

    fn load_saved_pose(&mut self, path: PathBuf, thumbnail: bool) {
        if !self.paused
            && self.installed
            && !self.busy()
            && self.check_mesh()
            && let Some(pose) = self.poses.iter().find(|pose| pose.path == path).cloned()
        {
            self.queue_saved_pose(pose, self.mesh.trim().to_owned(), thumbnail);
        }
    }

    fn queue_saved_pose(&mut self, pose: SavedPose, mesh: String, thumbnail: bool) {
        self.auto_outfit = false;
        self.active_character = self.character;
        let path = pose.path.clone();
        self.selected_pose = Some(pose);
        self.enqueue("saved_pose", mesh, Effect::Saved(path, thumbnail));
    }

    fn pose_menu_action(&mut self, action: PoseAction) {
        match action {
            PoseAction::Pointer(point) => self.pose_menu.cursor = point,
            PoseAction::Modifiers(modifiers) => self.pose_menu.modifiers = modifiers,
            PoseAction::Close => {
                self.pose_menu.popup = None;
                self.pose_menu.dialog = None;
            }
            _ if self.cutscene || !self.layout.browsing_poses() => {}
            PoseAction::RenameInput(name) => {
                if let Some(DialogState::Rename {
                    name: draft, error, ..
                }) = &mut self.pose_menu.dialog
                {
                    *draft = name;
                    *error = None;
                }
            }
            PoseAction::Confirm => self.confirm_pose_action(),
            _ if self.pose_menu.dialog.is_some() => {}
            PoseAction::Select(path) => {
                self.saved_selected_directory = None;
                let visible: Vec<_> = super::layout::visible_saved_poses(self, &self.layout)
                    .into_iter()
                    .map(|pose| pose.path.clone())
                    .collect();
                self.pose_menu.select(path.clone(), &visible);
                if !self
                    .pose_menu
                    .modifiers
                    .intersects(iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::SHIFT)
                {
                    self.load_saved_pose(path, false);
                }
            }
            PoseAction::Open(path) => {
                self.saved_selected_directory = None;
                if !self.poses.iter().any(|pose| pose.path == path) {
                    return;
                }
                if !self.pose_menu.selected.contains(&path) {
                    self.pose_menu.selected.clear();
                    self.pose_menu.selected.insert(path.clone());
                    self.pose_menu.anchor = Some(path);
                }
                self.pose_menu.popup = Some(self.pose_menu.cursor);
            }
            PoseAction::Rename
            | PoseAction::Delete(_)
            | PoseAction::Favorite
            | PoseAction::Capture => {
                self.pose_menu.popup = None;
                if self.busy() {
                    return;
                }
                let visible = super::layout::visible_saved_poses(self, &self.layout);
                let paths: Vec<_> = visible
                    .into_iter()
                    .filter(|pose| self.pose_menu.selected.contains(&pose.path))
                    .map(|pose| pose.path.clone())
                    .collect();
                match (action, paths.as_slice()) {
                    (PoseAction::Rename, [pose]) => {
                        let name = pose
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        self.pose_menu.dialog = Some(DialogState::Rename {
                            pose: pose.clone(),
                            name,
                            error: None,
                        });
                    }
                    (PoseAction::Delete(permanent), [_, ..]) => {
                        self.pose_menu.dialog = Some(DialogState::Delete {
                            poses: paths,
                            permanent,
                        });
                        if !self.confirm_delete {
                            self.confirm_pose_action();
                        }
                    }
                    (PoseAction::Favorite, [_, ..]) => {
                        let result = if paths.iter().all(|path| self.layout.pose_is_favorite(path))
                        {
                            self.layout.edit_pose_favorites(&paths, &[])
                        } else {
                            self.layout.edit_pose_favorites(&[], &paths)
                        };
                        if let Err(error) = result {
                            self.notice = format!("Could not save favorites. {error}");
                        }
                    }
                    (PoseAction::Capture, [path]) if self.installed && !self.paused => {
                        if self.active
                            && self
                                .selected_pose
                                .as_ref()
                                .is_some_and(|pose| pose.path == *path)
                        {
                            self.capture_thumbnail(path.clone());
                        } else {
                            self.load_saved_pose(path.clone(), true);
                        }
                    }
                    (PoseAction::Capture, [_, _, ..])
                        if self.installed && !self.paused && self.check_mesh() =>
                    {
                        let pending = super::layout::visible_saved_poses(self, &self.layout)
                            .into_iter()
                            .filter(|pose| self.pose_menu.selected.contains(&pose.path))
                            .cloned()
                            .collect();
                        self.playing = false;
                        self.finish_seek();
                        self.thumbnail_batch = Some(ThumbnailBatch {
                            pending,
                            mesh: self.mesh.trim().to_owned(),
                            total: paths.len(),
                            saved: 0,
                            first_error: None,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    fn confirm_pose_action(&mut self) {
        let Some(dialog) = self.pose_menu.dialog.take() else {
            return;
        };
        match dialog {
            DialogState::Rename { pose, name, .. } => match desktop::rename_pose(&pose, &name) {
                Ok(target) => {
                    if target != pose
                        && self.layout.pose_is_favorite(&pose)
                        && let Err(error) = self.layout.edit_pose_favorites(
                            std::slice::from_ref(&pose),
                            std::slice::from_ref(&target),
                        )
                    {
                        self.notice =
                            format!("Renamed the pose. Could not update favorites. {error}");
                    } else {
                        self.notice = format!("Renamed to {}", target.display());
                    }
                    if let Some(selected) = &mut self.selected_pose
                        && selected.path == pose
                    {
                        selected.path = target.clone();
                    }
                    self.pose_menu.selected.remove(&pose);
                    self.pose_menu.selected.insert(target.clone());
                    self.pose_menu.anchor = Some(target);
                    self.refresh_poses();
                }
                Err(error) => {
                    self.pose_menu.dialog = Some(DialogState::Rename {
                        pose,
                        name,
                        error: Some(error.to_string()),
                    });
                }
            },
            DialogState::Delete { poses, permanent } => {
                let result = desktop::delete_poses(&poses, permanent);
                let removed: Vec<_> = poses
                    .iter()
                    .filter(|path| !path.exists())
                    .filter(|path| self.layout.pose_is_favorite(path))
                    .cloned()
                    .collect();
                let favorites = if removed.is_empty() {
                    Ok(())
                } else {
                    self.layout.edit_pose_favorites(&removed, &[])
                };
                self.refresh_poses();
                self.notice = match (result, favorites) {
                    (Err(error), _) => format!("Could not delete all selected poses. {error}"),
                    (Ok(()), Err(error)) => {
                        format!("Deleted selected poses. Could not update favorites. {error}")
                    }
                    (Ok(()), Ok(())) if permanent => {
                        format!("Permanently deleted {} poses.", poses.len())
                    }
                    (Ok(()), Ok(())) => format!("Moved {} poses to the Recycle Bin.", poses.len()),
                };
            }
        }
    }

    pub fn can_edit_pose(&self) -> bool {
        self.editor_supported
            && self.thumbnail_batch.is_none()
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
        if self.thumbnail_batch.is_some() {
            return Some("Capturing selected pose thumbnails…");
        }
        if self.pending_thumbnail.is_some() {
            return Some("Waiting for the pose and camera to settle…");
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
                Effect::Cutscene => Some("Checking for a cutscene in Rebirth..."),
                Effect::Gameplay => Some("Loading gameplay animation…"),
                Effect::Outfit | Effect::BackgroundCharacter => Some("Loading character model…"),
                Effect::CharacterTab { .. } => Some("Switching character…"),
                Effect::Saved(..) => Some("Loading saved pose…"),
                Effect::EditorSample => Some("Reading preview bones…"),
                Effect::BlenderSample(_) => Some("Sampling the pose for Blender…"),
                Effect::Save(..) => Some("Saving pose…"),
                Effect::Screenshot(_, Some(_)) => Some("Capturing pose thumbnail…"),
                Effect::Screenshot(..) => Some("Capturing screenshot…"),
                Effect::Close => Some("Restoring Rebirth…"),
                Effect::None if command.action == "model" => Some("Loading character model…"),
                Effect::None if command.action == "play" => Some("Starting playback…"),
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
            iced::event::listen_with(|event, _, _| match event {
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                    iced::mouse::Button::Left,
                ))
                | iced::Event::Touch(
                    iced::touch::Event::FingerLifted { .. } | iced::touch::Event::FingerLost { .. },
                )
                | iced::Event::Window(window::Event::Unfocused) => Some(Message::SaveWorkspace),
                _ => None,
            }),
        ];
        if self.request.is_some()
            || !self.queue.is_empty()
            || self.thumbnail_batch.is_some()
            || self.pending_thumbnail.is_some()
            || self.seek_pending
            || self.scrub_at.is_some()
            || self.closing.is_some()
        {
            subscriptions.push(iced::time::every(Duration::from_millis(16)).map(|_| Message::Tick));
        } else if self.active || self.cutscene {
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
        if self.layout.browsing_poses() {
            subscriptions.push(iced::event::listen_with(super::pose_menu::event));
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
            Message::Setup(_)
            | Message::Settings(_)
            | Message::StudioTask(_, _)
            | Message::SaveWorkspace => {}
            Message::Layout(message) => {
                if matches!(
                    message,
                    LayoutMessage::Page(super::layout::Page::LightingEditor)
                ) {
                    self.reload_lighting_presets();
                }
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
                if !self.layout.browsing_poses() {
                    self.pose_menu.popup = None;
                    self.pose_menu.dialog = None;
                    self.pose_menu.modifiers = iced::keyboard::Modifiers::empty();
                }
            }
            Message::Mesh(value) => {
                if !self.cutscene {
                    self.mesh = value;
                }
            }
            Message::Seek(value) => self.seek(value),
            Message::SeekDone => self.finish_seek(),
            Message::ToggleStudioPause if !self.cutscene && !self.busy_except_pose_updates() => {
                if self.paused && self.check_mesh() {
                    self.paused = false;
                    self.restore_character_group = self.character_tabs.len() > 1;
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
            Message::PoseMenu(action) => self.pose_menu_action(action),
            Message::Job(job) => self.finish_job(job),
            Message::Tick => return self.tick(),
            Message::CameraInput(input) => self.camera_input(input),
            Message::CameraTick => self.move_camera(),
            Message::AnimationFrame(now) => self.animation_frame = now,
            Message::Update(_) => {}
        }
        Task::none()
    }

    fn action(&mut self, action: Action) -> Task<Message> {
        if self.cutscene
            && !matches!(
                action,
                Action::SelectCutscene(_)
                    | Action::PlayCutscene(_)
                    | Action::AttachCutscene
                    | Action::ReleaseCutscene
                    | Action::SelectCast(_)
                    | Action::PlayPause
                    | Action::Step(_)
                    | Action::StepSize(_)
            )
        {
            return Task::none();
        }
        match action {
            Action::SelectCutscene(_) | Action::PlayCutscene(_) | Action::AttachCutscene
                if self.installed && !self.busy() =>
            {
                let (scene, args) =
                    if let Action::SelectCutscene(scene) | Action::PlayCutscene(scene) = action {
                        let Some(id) = catalog_scene(scene) else {
                            self.notice = "Missing cutscene package metadata.".into();
                            return Task::none();
                        };
                        (
                            id,
                            if matches!(action, Action::PlayCutscene(_)) {
                                format!("{id} start")
                            } else {
                                id.to_owned()
                            },
                        )
                    } else {
                        ("", "current".into())
                    };
                if self.cutscene {
                    self.close_preview();
                    self.next_cutscene = Some((scene, args));
                    self.notice = "Closing the current cutscene…".into();
                } else {
                    self.resume_studio = !self.paused;
                    self.begin_cutscene(scene, args);
                }
            }
            Action::ReleaseCutscene if self.cutscene && !self.busy() => {
                self.notice = "Cutscene ended.".into();
                self.close_preview();
            }
            Action::SelectCast(name) => self.layout.select_cast(name),
            Action::AddCharacterTab => self.change_character_tab(None, None),
            Action::SelectCharacterTab(id) => self.change_character_tab(Some(id), None),
            Action::CloseCharacterTab(id) if self.character_tabs.len() > 1 => {
                let Some(index) = self.character_tabs.iter().position(|tab| tab.id == id) else {
                    return Task::none();
                };
                let neighbor = if index + 1 == self.character_tabs.len() {
                    index - 1
                } else {
                    index + 1
                };
                let target = if id == self.selected_character_tab {
                    self.character_tabs[neighbor].id
                } else {
                    self.selected_character_tab
                };
                self.change_character_tab(Some(target), Some(id));
            }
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
            Action::Outfit(outfit) if !self.busy() => {
                self.outfit_options_open = false;
                if !outfit.paths.iter().any(|path| path == &self.mesh)
                    && let Some(path) = outfit.paths.into_iter().next()
                {
                    self.mesh = path;
                    self.apply_mesh();
                }
            }
            Action::OutfitVariant(path) if !self.busy() => {
                if self.mesh != path && self.outfits.iter().any(|outfit| outfit.path == path) {
                    self.mesh = path;
                    self.apply_mesh();
                }
            }
            Action::OutfitOption(id, value) if !self.busy() => {
                if let Some(option) = self
                    .selected_outfit()
                    .and_then(|outfit| outfit.options.iter().find(|option| option.id == id))
                    && value < option.choices.len().max(2)
                {
                    self.outfit_choices
                        .insert((option.choice_path(&self.mesh).to_owned(), id), value);
                    self.sync_outfit_options();
                }
            }
            Action::ToggleOutfitOptions => self.outfit_options_open = !self.outfit_options_open,
            Action::CloseOutfitOptions => self.outfit_options_open = false,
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
            Action::SelectGameplay(clip)
                if !self.paused && !self.busy() && self.installed && self.check_mesh() =>
            {
                let Some((_, name)) = clip.rsplit_once('/') else {
                    return Task::none();
                };
                let object = format!("/Game/Motion/Player/{clip}.{name}");
                self.layout.select_scene(clip);
                self.auto_outfit = false;
                self.active_character = self.character;
                self.enqueue(
                    "load",
                    format!("{} {object}", self.mesh.trim()),
                    Effect::Gameplay,
                );
            }
            Action::PlayPause if self.session.is_some() && self.duration > 0 && !self.busy() => {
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
            Action::HideTitleMenu(value) if self.active && !self.busy() => {
                if self.title_menu_supported {
                    self.hide_title_menu = value;
                    self.title_menu_renewal = Instant::now() + Duration::from_secs(5);
                    self.control("title_menu", if value { "hide" } else { "show" });
                } else {
                    self.notice = "Restart Rebirth to load the updated title-menu controls.".into();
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
            Action::SavedSearch(value) => {
                self.saved_search = value;
                let visible: std::collections::BTreeSet<_> =
                    super::layout::visible_saved_poses(self, &self.layout)
                        .into_iter()
                        .map(|pose| pose.path.clone())
                        .collect();
                self.pose_menu
                    .selected
                    .retain(|path| visible.contains(path));
            }
            Action::SavedFolder(value) => self.saved_folder_draft = PathBuf::from(value),
            Action::NavigateSaved(nav) if self.pose_menu.dialog.is_none() => {
                self.navigate_saved(nav)
            }
            Action::SelectSavedDirectory(path) => {
                self.pose_menu.selected.clear();
                self.pose_menu.anchor = None;
                self.saved_selected_directory = Some(path);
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
                self.edit_lighting(LightingEdit::Select(LightingPreset::BuiltIn(index)));
            }
            Action::EditLighting(edit) => self.edit_lighting(edit),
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
            Action::ChooseBlender if !self.blender_working => {
                self.blender_working = true;
                let directory = self
                    .blender_executable()
                    .and_then(std::path::Path::parent)
                    .map(std::path::Path::to_owned);
                return desktop::worker(
                    move || {
                        let mut dialog = rfd::FileDialog::new()
                            .set_title("Choose Blender executable")
                            .add_filter("Executable", &["exe"])
                            .set_file_name("blender.exe");
                        if let Some(directory) = directory {
                            dialog = dialog.set_directory(directory);
                        }
                        JobResult::BlenderExecutable(dialog.pick_file())
                    },
                    Message::Job,
                );
            }
            Action::OpenBlenderDialog if self.can_export_blender() => self.blender_dialog = true,
            Action::CloseBlenderDialog => self.blender_dialog = false,
            Action::BlenderPortrait(output) => {
                if !std::mem::take(&mut self.blender_dialog) || !self.can_export_blender() {
                    return Task::none();
                }
                if !self.blender_sample_supported {
                    self.notice =
                        "Restart Rebirth with the updated rePoser bridge to render in Blender."
                            .into();
                    return Task::none();
                }
                let Some(exe) = self.blender_executable().map(std::path::Path::to_owned) else {
                    self.notice = "Choose Blender to render a Blender portrait.".into();
                    return Task::none();
                };
                let mapping = self.bridge.folder().join("Mappings.usmap");
                const BLENDER_CHARACTERS: [&str; CHARACTERS.len()] = [
                    "cloud",
                    "barret",
                    "tifa",
                    "aerith",
                    "red",
                    "yuffie",
                    "cait-sith",
                    "zack",
                    "sephiroth",
                    "vincent",
                    "cid",
                ];
                let portrait = crate::blender::Portrait {
                    exe,
                    mapping,
                    game: self.desktop.game.clone(),
                    folder: self.screenshot_folder.clone(),
                    character: BLENDER_CHARACTERS[self.character],
                    output,
                };
                self.playing = false;
                self.finish_seek();
                self.enqueue(
                    "blender_sample",
                    String::new(),
                    Effect::BlenderSample(portrait),
                );
            }
            _ => {}
        }
        Task::none()
    }

    fn begin_cutscene(&mut self, scene: &'static str, args: String) {
        self.auto_outfit = false;
        self.bridge_ready = false;
        self.pose_menu.popup = None;
        self.pose_menu.dialog = None;
        self.clear_parked_poses();
        self.reset_preview();
        self.layout.select_scene(scene);
        self.cutscene = true;
        self.cutscene_started = args.ends_with(" start");
        self.cutscene_problem = None;
        self.cutscene_deadline = Instant::now() + Duration::from_secs(120);
        self.paused = false;
        self.enqueue("cutscene", args, Effect::Cutscene);
    }

    /// Go back to where the cutscene was opened from.
    fn finish_cutscene(&mut self) {
        self.layout.select_scene("");
        self.paused = !(self.resume_studio && self.cutscene_started);
        if !self.paused {
            self.auto_outfit = self.installed;
            self.last_outfit_probe = None;
            self.restore_character_group = self.character_tabs.len() > 1;
        }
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

    fn reload_lighting_presets(&mut self) {
        if let Err(error) = self.lighting_editor.reload() {
            self.notice = format!("Could not read lighting presets. {error}");
        }
        if let Some(LightingPreset::File(filename)) = &self.lighting_editor.preset
            && !self.lighting_editor.files.contains(filename)
        {
            self.lighting_editor.preset = Some(LightingPreset::Manual);
        }
    }

    fn navigate_lighting(&mut self, nav: SavedNavigation) {
        let editor = &mut self.lighting_editor;
        match nav.navigate(
            &mut editor.directory,
            &mut editor.directory_text,
            &mut editor.back,
            &mut editor.forward,
            |path| !path.exists() || path.is_dir(),
        ) {
            Ok(changed) => {
                if changed {
                    if matches!(editor.preset, Some(LightingPreset::File(_))) {
                        editor.preset = Some(LightingPreset::Manual);
                    }
                    editor.files.clear();
                }
                self.reload_lighting_presets();
            }
            Err(path) => self.notice = format!("Could not open folder {}.", path.display()),
        }
    }

    fn edit_lighting(&mut self, edit: LightingEdit) {
        let editor = &mut self.lighting_editor;
        match edit {
            LightingEdit::Select(preset) => {
                match &preset {
                    LightingPreset::BuiltIn(index) => self.lighting = *index,
                    LightingPreset::File(filename) if editor.files.contains(filename) => {
                        if let Err(error) = editor.load(filename) {
                            self.notice = format!("Could not open lighting preset. {error}");
                            self.reload_lighting_presets();
                            return;
                        }
                    }
                    LightingPreset::Manual => {}
                    LightingPreset::File(_) => return,
                }
                editor.preset = Some(preset);
            }
            LightingEdit::Add if editor.lights.len() < lighting::MAX_LIGHTS => {
                editor.tab = editor.lights.len();
                editor
                    .lights
                    .push(lighting::FIELDS.map(|(_, _, value)| value).into());
                editor.preset = Some(LightingPreset::Manual);
            }
            LightingEdit::ApplyLightPreset(index, preset) if index < editor.lights.len() => {
                editor.lights[index] = preset.values.into();
                editor.preset = Some(LightingPreset::Manual);
            }
            LightingEdit::Remove(index) if index < editor.lights.len() => {
                editor.lights.remove(index);
                if index < editor.tab {
                    editor.tab -= 1;
                }
                editor.tab = editor.tab.min(editor.lights.len().saturating_sub(1));
                editor.preset = Some(LightingPreset::Manual);
            }
            LightingEdit::Value(index, field, _) | LightingEdit::Text(index, field, _)
                if index < editor.lights.len() && field < lighting::FIELDS.len() =>
            {
                let light = &mut editor.lights[index];
                let range = &lighting::FIELDS[field].1;
                let value = match edit {
                    LightingEdit::Value(_, _, value) => {
                        let value = value.clamp(*range.start(), *range.end());
                        light.text[field] = value.to_string();
                        value
                    }
                    LightingEdit::Text(_, _, text) => {
                        light.text[field] = text;
                        let Ok(value) = light.text[field].parse::<i32>() else {
                            return;
                        };
                        if !range.contains(&value) {
                            return;
                        }
                        value
                    }
                    _ => unreachable!(),
                };
                if light.values[field] == value {
                    return;
                }
                light.values[field] = value;
                editor.preset = Some(LightingPreset::Manual);
            }
            LightingEdit::Tab(index) if index < editor.lights.len() => {
                editor.tab = index;
                return;
            }
            LightingEdit::Directory(text) => {
                editor.directory_text = text.into();
                return;
            }
            LightingEdit::Navigate(nav) => {
                self.navigate_lighting(nav);
                return;
            }
            LightingEdit::Name(name) => {
                editor.name = name;
                return;
            }
            LightingEdit::Save if !editor.lights.is_empty() => match editor.save() {
                Ok(filename) => {
                    self.notice = format!("Saved lighting preset {filename}.");
                    editor.preset = Some(LightingPreset::File(filename));
                    editor.name.clear();
                    self.reload_lighting_presets();
                }
                Err(error) => {
                    self.notice = format!("Could not save lighting preset. {error}");
                    return;
                }
            },
            _ => return,
        }
        self.sync_lighting();
    }

    fn sync_lighting(&mut self) {
        if !self.active {
            return;
        }
        let wire = match self.lighting_editor.preset {
            Some(LightingPreset::Manual | LightingPreset::File(_))
                if self.manual_lighting_supported =>
            {
                self.lighting_editor.wire()
            }
            Some(LightingPreset::Manual | LightingPreset::File(_)) => {
                self.notice =
                    "Restart Rebirth to enable manual lighting in the updated bridge.".into();
                LIGHTING_KEYS[self.lighting].into()
            }
            _ => LIGHTING_KEYS[self.lighting].into(),
        };
        self.control("lighting", wire);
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

    fn default_mesh(character: usize) -> Option<&'static str> {
        include_str!("../data/character-meshes.tsv")
            .lines()
            .filter_map(|row| row.split_once('\t'))
            .find_map(|(owner, path)| (owner == IDS[character]).then_some(path))
    }

    pub fn character_tabs(&self) -> impl ExactSizeIterator<Item = (u64, &'static str)> + '_ {
        self.character_tabs.iter().map(|tab| {
            let character = tab
                .parked
                .as_ref()
                .map_or(self.character, |parked| parked.character);
            (tab.id, CHARACTERS[character])
        })
    }

    pub fn selected_character_tab(&self) -> u64 {
        self.selected_character_tab
    }

    pub fn can_change_character_tabs(&self) -> bool {
        self.character_tabs_supported
            && self.active
            && !self.paused
            && !self.auto_outfit
            && !self.busy()
            && self.pose_menu.dialog.is_none()
    }

    fn change_character_tab(&mut self, target: Option<u64>, removed: Option<u64>) {
        if !self.can_change_character_tabs() {
            if !self.character_tabs_supported && self.bridge_ready {
                self.notice = "Restart Rebirth to load the bridge with character tabs.".into();
            }
            return;
        }
        let (target, added) = if let Some(target) = target {
            if !self.character_tabs.iter().any(|tab| tab.id == target)
                || (target == self.selected_character_tab && removed.is_none())
            {
                return;
            }
            (target, None)
        } else {
            let Some(character) = (0..CHARACTERS.len())
                .filter(|&index| Self::default_mesh(index).is_some())
                .min_by_key(|&index| {
                    self.character_tabs
                        .iter()
                        .filter(|tab| {
                            tab.parked
                                .as_ref()
                                .map_or(self.character, |parked| parked.character)
                                == index
                        })
                        .count()
                })
            else {
                return;
            };
            let target = self.next_character_tab;
            self.next_character_tab += 1;
            (target, Some(character))
        };
        let mesh = added
            .and_then(Self::default_mesh)
            .or_else(|| {
                self.character_tabs
                    .iter()
                    .find(|tab| tab.id == target)
                    .and_then(|tab| tab.parked.as_ref())
                    .and_then(|parked| {
                        let path = parked.mesh.trim();
                        if valid_object(path) {
                            Some(path)
                        } else {
                            Self::default_mesh(parked.character)
                        }
                    })
            })
            .filter(|mesh| valid_object(mesh))
            .unwrap_or("-");
        let args = format!("{target} {mesh} {}", removed.unwrap_or_default());

        self.finish_seek();
        if self.playing && target != self.selected_character_tab {
            self.control("pause", "");
        }
        self.enqueue(
            "character_tab",
            args,
            Effect::CharacterTab {
                target,
                added,
                removed,
            },
        );
    }

    fn finish_character_tab(&mut self, target: u64, added: Option<usize>, removed: Option<u64>) {
        if target != self.selected_character_tab {
            let parked = CharacterPreview {
                character: self.character,
                mesh: std::mem::take(&mut self.mesh),
                outfits: std::mem::take(&mut self.outfits),
                outfit_choices: std::mem::take(&mut self.outfit_choices),
                model_axes: std::mem::take(&mut self.model_axes),
                timeline: CharacterTimeline {
                    scene: self.layout.selected_scene(),
                    session: self.session.take(),
                    is_scene: self.is_scene,
                    in_shot: self.in_shot,
                    duration: self.duration,
                    position: self.position,
                    original: self.original,
                    jumps: std::mem::take(&mut self.jumps),
                    full_scene: self.full_scene,
                },
                selected_pose: self.selected_pose.take(),
                pose_editor: self.pose_editor.take(),
                editor_applied: self.editor_applied,
                editor_sample_attempted: self.editor_sample_attempted,
            };
            if let Some(tab) = self
                .character_tabs
                .iter_mut()
                .find(|tab| tab.id == self.selected_character_tab)
            {
                tab.parked = Some(parked);
            }
            let timeline = if let Some(character) = added {
                self.character_tabs.push(CharacterTab {
                    id: target,
                    parked: None,
                });
                self.character = character;
                self.stock_outfits();
                self.clear_pose_editor();
                CharacterTimeline {
                    in_shot: true,
                    ..Default::default()
                }
            } else {
                let tab = self
                    .character_tabs
                    .iter_mut()
                    .find(|tab| tab.id == target)
                    .expect("existing character tab");
                let parked = tab.parked.take().expect("inactive character state");
                self.character = parked.character;
                self.mesh = parked.mesh;
                self.outfits = parked.outfits;
                self.outfit_choices = parked.outfit_choices;
                self.model_axes = parked.model_axes;
                self.selected_pose = parked.selected_pose;
                self.pose_editor = parked.pose_editor;
                self.editor_applied = parked.editor_applied;
                self.editor_sample_attempted = parked.editor_sample_attempted;
                parked.timeline
            };
            self.selected_character_tab = target;
            self.outfit_options_open = false;
            self.active_character = self.character;
            self.layout.set_character(IDS[self.character]);
            self.layout.select_scene(timeline.scene);
            self.session = timeline.session;
            self.is_scene = timeline.is_scene;
            self.in_shot = timeline.in_shot;
            self.duration = timeline.duration;
            self.position = timeline.position;
            self.original = timeline.original;
            self.jumps = timeline.jumps;
            self.full_scene = timeline.full_scene;
            self.playing = false;
            self.position_sampled_at = Instant::now();
            self.camera_keys_held = 0;
            self.camera_remainder = [0.; 6];
            // Camera controls describe the current view. Model controls belong to the tab.
            self.control(
                "view",
                format!(
                    "{},{},{}",
                    self.axes.map(|value| value.to_string()).join(","),
                    self.camera_look[0].round(),
                    self.camera_look[1].round()
                ),
            );
            self.axis_text = self.slider_axes().map(|value| value.to_string());
            self.framing.clear();
            self.pose_menu.selected.clear();
            self.pose_menu.anchor = None;
            self.refresh_poses();
        }
        if let Some(id) = removed {
            self.character_tabs.retain(|tab| tab.id != id);
        }
        self.notice = format!("{} model ready.", CHARACTERS[self.character]);
    }

    fn queue_background_characters(&mut self) {
        let pending: Vec<_> = self
            .character_tabs
            .iter()
            .filter_map(|tab| {
                let parked = tab.parked.as_ref()?;
                let mesh = parked.mesh.trim();
                let mesh = if valid_object(mesh) {
                    mesh
                } else {
                    Self::default_mesh(parked.character)?
                };
                let args = parked
                    .outfits
                    .iter()
                    .find(|outfit| outfit.path.eq_ignore_ascii_case(mesh))
                    .filter(|outfit| {
                        self.supports_outfit_options(outfit) && !outfit.options.is_empty()
                    })
                    .map(|outfit| outfit.wardrobe_args(&parked.outfit_choices));
                Some(if let Some(args) = args {
                    format!("{} {args}", tab.id)
                } else {
                    format!("{} {mesh}", tab.id)
                })
            })
            .collect();
        for args in pending {
            self.enqueue("character_background", args, Effect::BackgroundCharacter);
        }
    }

    fn clear_parked_poses(&mut self) {
        for tab in &mut self.character_tabs {
            if let Some(parked) = &mut tab.parked {
                parked.timeline = CharacterTimeline {
                    in_shot: true,
                    ..Default::default()
                };
                parked.selected_pose = None;
                parked.pose_editor = None;
                parked.editor_applied = false;
                parked.editor_sample_attempted = false;
                parked.model_axes = [0; 6];
            }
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
        let mesh = self.mesh.trim();
        let args = if self.character_tabs_supported {
            format!("{mesh} {}", self.selected_character_tab)
        } else {
            mesh.to_owned()
        };
        self.enqueue("outfit", args, Effect::Outfit);
    }

    fn seek(&mut self, value: u32) {
        if self.session.is_some() && self.duration > 0 && !self.busy() {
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
        self.pending_thumbnail = None;
        self.hide_title_menu = false;
        self.thumbnail_batch = None;
        self.auto_outfit = false;
        self.next_cutscene = None;
        self.cutscene_retry = None;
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
        self.outfit_options_open = false;
        if let Some(path) = Self::default_mesh(self.character) {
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
        crate::outfits::group_stock(&mut self.outfits);
    }

    fn add_outfit(&mut self, path: &str, label: &str) {
        if valid_object(path)
            && !crate::outfits::is_stock_option_asset(path)
            && !self
                .outfits
                .iter()
                .any(|outfit| outfit.path.eq_ignore_ascii_case(path))
        {
            self.outfits.push(Outfit::plain(path, label));
        }
    }

    pub fn selected_outfit(&self) -> Option<&Outfit> {
        self.outfits
            .iter()
            .find(|outfit| outfit.path.eq_ignore_ascii_case(self.mesh.trim()))
    }

    pub fn modular_outfit_supported(&self) -> bool {
        self.selected_outfit()
            .is_some_and(|outfit| self.supports_outfit_options(outfit))
    }

    fn supports_outfit_options(&self, outfit: &Outfit) -> bool {
        self.outfit_options_supported
            && outfit.options.iter().all(|option| match option.slot {
                crate::outfits::Slot::Attachment(_) => self.blood_options_supported,
                crate::outfits::Slot::ZackDirt => self.stock_appearance_options_supported,
                _ => true,
            })
    }

    pub fn outfit_choice(&self, option: &crate::outfits::ModularOption) -> usize {
        option.choice(&self.mesh, &self.outfit_choices)
    }

    fn sync_outfit_options(&mut self) {
        if self.active
            && let Some(outfit) = self
                .selected_outfit()
                .filter(|outfit| self.supports_outfit_options(outfit) && !outfit.options.is_empty())
        {
            let args = outfit.wardrobe_args(&self.outfit_choices);
            self.control("outfit_options", args);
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
        if let Some(selected) = &self.selected_pose {
            self.selected_pose = self
                .poses
                .iter()
                .find(|pose| pose.path == selected.path)
                .cloned();
        }
        self.pose_menu
            .selected
            .retain(|path| self.poses.iter().any(|pose| pose.path == *path));
        self.updated_thumbnails
            .retain(|path, _| self.poses.iter().any(|pose| pose.path == *path));
    }

    fn finish_pose_save(&mut self, target: PathBuf, thumbnail: bool) {
        self.notice = format!("Saved {}", target.display());
        self.refresh_poses();
        if thumbnail && self.closing.is_none() {
            self.capture_thumbnail(target);
        }
    }

    fn capture_thumbnail(&mut self, target: PathBuf) {
        self.playing = false;
        self.finish_seek();
        self.pending_thumbnail = Some((target, None));
    }

    fn capture_settled_thumbnail(&mut self) {
        let Some((_, started)) = &mut self.pending_thumbnail else {
            return;
        };
        if started.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(900) {
            return;
        }
        let (target, _) = self.pending_thumbnail.take().unwrap();
        let geometry = self
            .frame
            .as_ref()
            .and_then(Frame::geometry)
            .or_else(|| self.geometry.clone());
        let size = geometry.as_deref().and_then(|geometry| {
            let mut fields = geometry.split(',');
            let width = fields.next()?.parse::<u32>().ok()?;
            let height = fields.next()?.parse::<u32>().ok()?;
            ((8..=16384).contains(&width) && (8..=16384).contains(&height))
                .then_some((width, height))
        });
        let Some((width, height)) = size else {
            self.finish_thumbnail(&target, Err("Rebirth viewport size is unavailable.".into()));
            return;
        };
        let capture = Capture {
            transparent: true,
            ..Capture::default()
        };
        self.enqueue(
            "screenshot",
            format!(
                "1{} {width},{height}",
                if self.character_tabs.len() > 1 {
                    ":solo"
                } else {
                    ""
                }
            ),
            Effect::Screenshot(capture, Some(target)),
        );
    }

    fn finish_thumbnail(&mut self, target: &std::path::Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                // A new handle makes the renderer reload an overwritten PNG.
                if let Ok(bytes) = fs::read(desktop::pose_thumbnail_path(target)) {
                    self.updated_thumbnails.insert(
                        target.to_owned(),
                        iced::widget::image::Handle::from_bytes(bytes),
                    );
                }
                self.refresh_poses();
                if let Some(batch) = &mut self.thumbnail_batch {
                    batch.saved += 1;
                }
                self.notice = format!("Saved thumbnail for {}.", target.display());
            }
            Err(error) => {
                self.notice = format!(
                    "Could not capture a thumbnail for {}. {error}",
                    target.display()
                );
                if let Some(batch) = &mut self.thumbnail_batch {
                    batch.first_error.get_or_insert_with(|| self.notice.clone());
                }
            }
        }
    }

    pub fn pose_thumbnail(&self, pose: &SavedPose) -> Option<iced::widget::image::Handle> {
        let path = pose.thumbnail.as_ref()?;
        Some(
            self.updated_thumbnails
                .get(&pose.path)
                .cloned()
                .unwrap_or_else(|| iced::widget::image::Handle::from_path(path)),
        )
    }

    fn advance_thumbnail_batch(&mut self) {
        let Some(batch) = &mut self.thumbnail_batch else {
            return;
        };
        if let Some(pose) = batch.pending.pop_front() {
            let mesh = batch.mesh.clone();
            self.queue_saved_pose(pose, mesh, true);
        } else {
            let batch = self.thumbnail_batch.take().unwrap();
            self.notice = format!(
                "Captured {} of {} pose thumbnails.",
                batch.saved, batch.total
            );
            if let Some(error) = batch.first_error {
                self.notice.push(' ');
                self.notice.push_str(&error);
            }
        }
    }

    fn refresh_saved_folder(&mut self) {
        self.saved_directories = fs::read_dir(&self.saved_folder)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        self.saved_directories.sort_by_cached_key(|path| {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
        });
        self.refresh_poses();
    }

    fn navigate_saved(&mut self, nav: SavedNavigation) {
        self.pose_menu.popup = None;
        match nav.navigate(
            &mut self.saved_folder,
            &mut self.saved_folder_draft,
            &mut self.saved_back,
            &mut self.saved_forward,
            std::path::Path::is_dir,
        ) {
            Ok(changed) => {
                if changed {
                    self.saved_folder_revision = self.saved_folder_revision.wrapping_add(1);
                    self.saved_search.clear();
                    self.pose_menu.selected.clear();
                    self.pose_menu.anchor = None;
                    self.saved_selected_directory = None;
                }
                self.refresh_saved_folder();
            }
            Err(path) => self.notice = format!("Could not open folder {}.", path.display()),
        }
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
            JobResult::Meshes(index, Ok((running, outfits))) if index == self.character => {
                for outfit in outfits {
                    if let Some(existing) = self
                        .outfits
                        .iter_mut()
                        .find(|entry| entry.path.eq_ignore_ascii_case(&outfit.path))
                    {
                        *existing = outfit;
                    } else {
                        self.outfits.push(outfit);
                    }
                }
                if running && self.closing.is_none() {
                    self.control("catalog", IDS[self.character]);
                }
                self.sync_outfit_options();
            }
            JobResult::Meshes(index, Err(error)) if index == self.character => self.notice = error,
            JobResult::Folder(folder, Some(path)) => match folder {
                Folder::Pose => self.pose_folder = path,
                Folder::Screenshot => self.screenshot_folder = path,
            },
            JobResult::Export(id, pose, result) => {
                self.exporting = false;
                if let Some(pose) = pose {
                    self.finish_thumbnail(&pose, result.map(|_| ()));
                } else {
                    self.notice = result
                        .map(|path| format!("Saved {path}"))
                        .unwrap_or_else(|error| error);
                }
                self.enqueue("screenshot_done", id, Effect::None);
            }
            JobResult::BlenderExecutable(path) => {
                self.blender_working = false;
                if let Some(path) = path {
                    if path.is_absolute()
                        && path.is_file()
                        && path
                            .file_name()
                            .is_some_and(|name| name.eq_ignore_ascii_case("blender.exe"))
                    {
                        self.blender_override = path;
                    } else {
                        self.notice = "Choose an existing blender.exe file.".into();
                    }
                }
            }
            JobResult::BlenderPortrait(result) => {
                self.blender_working = false;
                self.notice = match result {
                    Ok(portrait) => {
                        let mut notice = format!("Saved {}", portrait.path.display());
                        if let Some(warning) = portrait.studio_warning {
                            notice.push_str(". ");
                            notice.push_str(&warning);
                        }
                        notice
                    }
                    Err(error) => error,
                };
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
            full_depth_size: None,
            signal_color_ready: false,
            started: 0,
        };
        let flags = format!(
            "{}{}{}",
            self.scale,
            if self.max_quality { ":max" } else { "" },
            if self.shop_portrait && self.character_tabs.len() > 1 {
                ":solo"
            } else {
                ""
            },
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
            Effect::Screenshot(capture, None),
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
                let timeout = if self.cutscene
                    || matches!(request.command.action, "play" | "blender_sample")
                {
                    60
                } else {
                    12
                };
                (request.sent.elapsed() >= Duration::from_secs(timeout)).then(|| {
                    self.bridge.withdraw(&request.id);
                    Err("Rebirth did not respond. Check the rePoser native bridge log.".into())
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
        if self.scrub_at.is_some_and(|at| {
            scrub_ended(
                at.elapsed(),
                self.cutscene,
                super::camera_keys::pointer_held(),
            )
        }) {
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
        if let Some((args, _)) = self
            .cutscene_retry
            .take_if(|(_, due)| Instant::now() >= *due)
        {
            self.enqueue("cutscene", args, Effect::Cutscene);
        }
        if self.cutscene
            && self.session.is_some()
            && self.queue.is_empty()
            && self.scrub_at.is_none()
            && self.last_status.elapsed() >= Duration::from_millis(200)
        {
            self.control("status", "");
        }
        if self.queue.is_empty() && self.active {
            if self.hide_title_menu && Instant::now() >= self.title_menu_renewal {
                self.title_menu_renewal = Instant::now() + Duration::from_secs(5);
                self.control("title_menu", "hide");
            }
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
        if self.queue.is_empty() && self.closing.is_none() {
            if self.pending_thumbnail.is_some() {
                self.capture_settled_thumbnail();
            } else {
                self.advance_thumbnail_batch();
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
                        if self.thumbnail_batch.take().is_some() {
                            self.queue.clear();
                        }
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
            if let Effect::Screenshot(capture, _) = &mut command.effect {
                capture.started = desktop::now_ms();
            }
            match self
                .bridge
                .send_with(&wire, owner, |folder, id| match &command.effect {
                    Effect::Scene(manifest) if !manifest.is_empty() => {
                        fs::write(folder.join(format!("studio-scene-{id}.tsv")), manifest)?;
                        Ok(format!(" {id}"))
                    }
                    Effect::Saved(path, _) => {
                        desktop::stage_pose(path, &folder.join(format!("studio-pose-{id}.tsv")))?;
                        Ok(format!(" {id}"))
                    }
                    Effect::EditorPreview(snapshot) => {
                        fs::write(folder.join(format!("studio-pose-{id}.tsv")), snapshot)?;
                        Ok(format!(" {id}"))
                    }
                    Effect::EditorSample => Ok(format!(" {id}")),
                    Effect::BlenderSample(portrait) => {
                        let mapping = if portrait.needs_mapping() { " map" } else { "" };
                        Ok(format!(" {id}{mapping}"))
                    }
                    Effect::Save(..) => Ok(format!(" studio-{id}")),
                    Effect::Screenshot(..) => Ok(format!(" {id}")),
                    _ => Ok(String::new()),
                }) {
                Ok(id) => {
                    self.blocked_since = None;
                    if matches!(
                        command.effect,
                        Effect::Scene(_)
                            | Effect::Gameplay
                            | Effect::Cutscene
                            | Effect::Saved(..)
                            | Effect::Outfit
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
                    if let Some(target) = command.effect.thumbnail_target() {
                        self.finish_thumbnail(
                            target,
                            Err(format!("Could not send the command to Rebirth. {error}")),
                        );
                    } else {
                        if matches!(command.effect, Effect::CheckBridge)
                            && self.thumbnail_batch.take().is_some()
                        {
                            self.queue.clear();
                        }
                        self.notice = format!("Could not send the command to Rebirth. {error}");
                    }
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
        // A poll sent before Release can finish while end_studio is queued.
        if self.cutscene
            && matches!(command.action, "status" | "play" | "pause" | "seek")
            && self.queue.iter().any(|c| c.action == "end_studio")
        {
            return Task::none();
        }
        let detail = match result {
            Ok(detail) => detail,
            Err(error) => {
                self.notice = error;
                self.playing = false;
                if command.action == "cutscene"
                    && self.notice.contains(UNLOADING)
                    && Instant::now() < self.cutscene_deadline
                {
                    self.notice = "Waiting for the previous cutscene to unload…".into();
                    self.cutscene_retry =
                        Some((command.args, Instant::now() + Duration::from_millis(400)));
                    return Task::none();
                }
                if self.cutscene
                    && matches!(
                        command.action,
                        "status" | "play" | "pause" | "seek" | "cutscene"
                    )
                {
                    self.close_preview();
                    self.cutscene_problem = Some(self.notice.clone());
                    return Task::none();
                }
                match command.effect {
                    Effect::None if command.action == "title_menu" => self.hide_title_menu = false,
                    Effect::CheckBridge => {
                        if self.cutscene {
                            self.cutscene = false;
                            self.paused = true;
                        }
                        self.thumbnail_batch = None;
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
                            UNLOADING,
                        ]
                        .iter()
                        .any(|message| self.notice.contains(message));
                        self.reset_preview();
                        self.auto_outfit = waiting && self.closing.is_none();
                        if self.auto_outfit {
                            self.notice = "Waiting for Rebirth to finish loading…".into();
                        }
                    }
                    Effect::Saved(target, true) => {
                        self.reset_preview();
                        self.finish_thumbnail(&target, Err(self.notice.clone()));
                    }
                    Effect::Scene(_)
                    | Effect::Gameplay
                    | Effect::Saved(..)
                    | Effect::EditorPreview(_) => self.reset_preview(),
                    Effect::Screenshot(_, pose) => {
                        self.control("screenshot_done", id);
                        if let Some(pose) = pose {
                            self.finish_thumbnail(&pose, Err(self.notice.clone()));
                        }
                    }
                    Effect::Close => {
                        self.paused |= self.cutscene;
                        self.next_cutscene = None;
                        self.clear_parked_poses();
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
            Effect::Cutscene => {
                self.session = Some(id);
                self.last_status = Instant::now();
                self.read_time(&detail);
            }
            Effect::CheckBridge => {
                self.bridge_ready = detail.lines().any(|line| line == "lighting_presets_v2");
                self.manual_lighting_supported =
                    detail.lines().any(|line| line == "manual_lighting_v1");
                self.editor_supported = detail.lines().any(|line| line == "pose_editor_v2");
                self.blender_sample_supported =
                    detail.lines().any(|line| line == "blender_sample_v2");
                self.title_menu_supported = detail.lines().any(|line| line == "title_menu_v1");
                self.outfit_options_supported =
                    detail.lines().any(|line| line == "outfit_options_v1");
                self.blood_options_supported =
                    detail.lines().any(|line| line == "outfit_options_v2");
                self.stock_appearance_options_supported =
                    detail.lines().any(|line| line == "outfit_options_v3");
                self.character_tabs_supported =
                    detail.lines().any(|line| line == "character_tabs_v1");
                if !self.bridge_ready
                    || (self.cutscene && !detail.lines().any(|line| line == "full_cutscenes_v7"))
                {
                    if self.cutscene {
                        self.cutscene = false;
                        self.paused = true;
                    }
                    self.thumbnail_batch = None;
                    self.queue.clear();
                    self.notice = "Restart Rebirth to load the updated rePoser bridge.".into();
                    if let Some(id) = self.closing.take() {
                        return window::close(id);
                    }
                }
            }
            Effect::CharacterTab {
                target,
                added,
                removed,
            } => {
                self.finish_character_tab(target, added, removed);
                self.sync_outfit_options();
                if detail == "character_reloaded" && added.is_none() {
                    self.clear_pose_editor();
                    self.selected_pose = None;
                    self.layout.select_scene("");
                    self.session = None;
                    self.is_scene = false;
                    self.in_shot = true;
                    self.duration = 0;
                    self.position = 0;
                    self.original = None;
                    self.jumps.clear();
                    self.full_scene = false;
                    self.model_axes = [0; 6];
                    self.axis_text = self.slider_axes().map(|value| value.to_string());
                } else if !detail.is_empty() && detail != "character_reloaded" {
                    self.read_time(&detail);
                }
                self.update_frame();
                if added.is_some() {
                    return self.discover();
                }
            }
            Effect::BackgroundCharacter => {}
            Effect::Scene(_) | Effect::Gameplay | Effect::Saved(..) | Effect::Outfit => {
                self.clear_pose_editor();
                if command.action != "saved_pose" {
                    self.selected_pose = None;
                }
                self.active = true;
                self.in_shot = true;
                self.is_scene = command.action == "scene";
                self.session = matches!(command.action, "scene" | "load").then_some(id);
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
                    "outfit" => self.cutscene_problem.take().unwrap_or_else(|| {
                        format!("{} model ready.", CHARACTERS[self.active_character])
                    }),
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
                self.sync_lighting();
                self.control("physics", on_off(self.physics));
                self.control("wind", "off");
                self.sync_outfit_options();
                if command.action == "outfit" && std::mem::take(&mut self.restore_character_group) {
                    self.queue_background_characters();
                }
                if let Effect::Saved(path, true) = command.effect {
                    self.capture_thumbnail(path);
                }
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
            Effect::BlenderSample(portrait) => {
                let path = self.bridge.folder().join(format!("studio-pose-{id}.tsv"));
                let snapshot = fs::read_to_string(&path);
                let _ = fs::remove_file(path);
                let mut lines = detail.lines();
                let mesh = lines.next().filter(|mesh| valid_object(mesh));
                if let Some(time) = lines.next().filter(|line| !line.is_empty()) {
                    self.read_time(time);
                }
                let view = lines.next();
                match (mesh, snapshot, view) {
                    (Some(mesh), Ok(snapshot), Some(view)) => {
                        self.blender_working = true;
                        self.notice = match portrait.output {
                            crate::blender::Output::Screenshot => {
                                "Exporting the preview and rendering it in Blender…"
                            }
                            crate::blender::Output::Scene => {
                                "Saving the preview as a Blender scene…"
                            }
                        }
                        .into();
                        let mesh = mesh.to_owned();
                        let view = view.to_owned();
                        let attachments: Vec<_> = lines.map(str::to_owned).collect();
                        return desktop::worker(
                            move || {
                                JobResult::BlenderPortrait(portrait.render(
                                    &mesh,
                                    &attachments,
                                    &snapshot,
                                    &view,
                                ))
                            },
                            Message::Job,
                        );
                    }
                    (_, Err(error), _) => {
                        self.notice = format!("Could not read preview bones. {error}")
                    }
                    _ => self.notice = "Could not read the preview mesh and camera.".into(),
                }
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
            Effect::Screenshot(capture, pose) => {
                self.read_time(&detail);
                self.exporting = true;
                self.notice = "Waiting for Rebirth to finish the screenshot…".into();
                let desktop = self.desktop.clone();
                let scripts = self.bridge.folder().to_owned();
                return desktop::worker(
                    move || {
                        let result = desktop.export(&scripts, &id, &capture, pose.as_deref());
                        JobResult::Export(id, pose, result)
                    },
                    Message::Job,
                );
            }
            Effect::Close => {
                let was_cutscene = self.cutscene;
                self.clear_parked_poses();
                self.reset_preview();
                if was_cutscene {
                    if self.closing.is_none()
                        && let Some((scene, args)) = self.next_cutscene.take()
                    {
                        self.begin_cutscene(scene, args);
                        return Task::none();
                    }
                    self.finish_cutscene();
                } else {
                    self.notice = if self.paused {
                        "rePoser paused."
                    } else {
                        "Preview closed."
                    }
                    .into();
                }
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
                    if command.action == "model" {
                        self.sync_outfit_options();
                    }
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
        self.cutscene = false;
        self.hide_title_menu = false;
        self.clear_pose_editor();
        self.selected_pose = None;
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
        if self.cutscene {
            match detail.trim() {
                "loading" => {
                    self.notice = format!("Loading {} in Rebirth...", self.layout.selected_scene());
                    return;
                }
                "waiting" => {
                    self.notice = match self.layout.selected_scene() {
                        "" => "Waiting for a cutscene in Rebirth...".into(),
                        id => format!("Waiting for {id} in Rebirth..."),
                    };
                    return;
                }
                "multiple" => {
                    self.notice = "Waiting for a single matching cinematic player...".into();
                    return;
                }
                _ => {}
            }
        }
        let fields: Vec<_> = detail.lines().next().unwrap_or("").split('\t').collect();
        if let [position, duration, rest @ ..] = fields.as_slice()
            && let (Some(position), Some(duration)) = (millis(position), millis(duration))
        {
            self.position = position.min(duration);
            self.position_sampled_at = Instant::now();
            if self.cutscene {
                if self.duration == 0 && duration > 0 {
                    if let Some(id) = rest.get(1).and_then(|id| catalog_scene(id)) {
                        self.layout.select_scene(id);
                    }
                    self.notice = if self.cutscene_started {
                        "Cutscene ready."
                    } else {
                        "Attached to the live cutscene."
                    }
                    .into();
                }
                self.playing = rest.first() == Some(&"playing");
            }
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
fn catalog_scene(id: &str) -> Option<&'static str> {
    include_str!("../data/scene-details.tsv")
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(name, _)| (name == id).then_some(name))
}

fn millis(value: &str) -> Option<u32> {
    let ms = value.parse::<f64>().ok()? * 1000.;
    (0.0..=u32::MAX as f64)
        .contains(&ms)
        .then(|| ms.floor() as u32)
}
/// Settle after a pause in input. In a full cutscene that wakes the cast and can
/// replay a lead-in, so wait until the mouse lets go of the timeline.
fn scrub_ended(idle: Duration, cutscene: bool, held: bool) -> bool {
    idle >= Duration::from_millis(120) && !(cutscene && held)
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
    fn individual_presets_replace_only_the_target_light_and_save_with_the_set() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        studio.lighting_editor.directory = folder.path().join("Lighting");
        studio.edit_lighting(LightingEdit::Add);
        studio.edit_lighting(LightingEdit::Add);
        let first = studio.lighting_editor.lights[0].values;

        for preset in lighting::LIGHT_PRESETS {
            studio.edit_lighting(LightingEdit::ApplyLightPreset(1, preset));
            assert_eq!(studio.lighting_editor.lights[0].values, first);
            assert_eq!(studio.lighting_editor.lights[1].values, preset.values);
            assert_eq!(
                studio.lighting_editor.lights[1].text,
                preset.values.map(|value| value.to_string())
            );
            assert_eq!(studio.lighting_editor.preset, Some(LightingPreset::Manual));
        }

        let wire = studio.lighting_editor.wire();
        studio.edit_lighting(LightingEdit::Name("Portrait".into()));
        studio.edit_lighting(LightingEdit::Save);
        studio.edit_lighting(LightingEdit::Remove(1));
        studio.edit_lighting(LightingEdit::Select(LightingPreset::File(
            "Portrait.lighting.json".into(),
        )));
        assert_eq!(studio.lighting_editor.wire(), wire);
    }

    #[test]
    fn cutscene_selection_and_transport_stay_independent_of_the_selected_mesh() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        studio.installed = true;
        studio.paused = true;
        studio.mesh.clear();
        assert!(catalog_scene("unknown").is_none());
        let _ = studio.action(Action::SelectCutscene("EV_GOLDE_0020"));
        let command = studio.queue.pop_front().unwrap();
        assert_eq!(command.action, "cutscene");
        assert_eq!(command.args, "EV_GOLDE_0020");
        let reply = |command| Request {
            id: "42".into(),
            command,
            sent: Instant::now(),
        };
        let _ = studio.receive(reply(command), Ok("waiting".into()));
        assert!(studio.cutscene && !studio.active && !studio.can_save_pose());
        studio.read_time("1.5\t10.0\tplaying");
        assert!(studio.playing);
        studio.seek(12500);
        studio.finish_seek();
        let seek = studio.queue.pop_front().unwrap();
        assert_eq!((seek.action, seek.args.as_str()), ("seek", "10.000"));
        let _ = studio.receive(reply(seek), Ok("9.966667\t10.0\tpaused".into()));
        assert!(!studio.playing);
        assert_eq!(studio.position, 9966);
        studio.control("status", "");
        let poll = studio.queue.pop_front().unwrap();
        let _ = studio.action(Action::ReleaseCutscene);
        let _ = studio.receive(reply(poll), Ok("waiting".into()));
        assert_eq!(studio.notice, "Cutscene ended.");
        let close = studio.queue.pop_front().unwrap();
        assert_eq!(close.action, "end_studio");
        let _ = studio.receive(reply(close), Ok(String::new()));
        assert!(!studio.cutscene && studio.session.is_none());
        let _ = studio.action(Action::PlayCutscene("EV_GOLDE_0020"));
        let launch = studio.queue.pop_front().unwrap();
        assert_eq!(launch.action, "cutscene");
        assert_eq!(launch.args, "EV_GOLDE_0020 start");
        let _ = studio.receive(reply(launch), Ok("loading".into()));
        assert!(studio.cutscene && !studio.playing);
        let _ = studio.action(Action::ReleaseCutscene);
        let cancel = studio.queue.pop_front().unwrap();
        assert_eq!(cancel.action, "end_studio");
        let _ = studio.receive(reply(cancel), Ok(String::new()));
        let _ = studio.action(Action::AttachCutscene);
        assert_eq!(studio.queue.pop_front().unwrap().args, "current");
    }

    #[test]
    fn choosing_another_cutscene_waits_for_the_first_and_ending_it_reopens_the_studio() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        studio.installed = true;
        studio.paused = false;
        let reply = |command| Request {
            id: "42".into(),
            command,
            sent: Instant::now(),
        };
        let _ = studio.action(Action::PlayCutscene("EV_GOLDE_0020"));
        let first = studio.queue.pop_front().unwrap();
        let _ = studio.receive(reply(first), Ok("1.0\t10.0\tplaying".into()));

        let _ = studio.action(Action::PlayCutscene("EV_CORLE_0500"));
        let close = studio.queue.pop_front().unwrap();
        assert_eq!(close.action, "end_studio");
        assert!(studio.queue.is_empty());
        let _ = studio.receive(reply(close), Ok(String::new()));
        let second = studio.queue.pop_front().unwrap();
        assert_eq!(second.args, "EV_CORLE_0500 start");
        assert_eq!(studio.layout.selected_scene(), "EV_CORLE_0500");

        // The field can still be coming back from the first scene.
        let wait = "The previous scene is still unloading. Try again in a moment.";
        let _ = studio.receive(reply(second), Err(wait.into()));
        assert!(studio.cutscene && studio.queue.is_empty());
        assert_eq!(
            studio.cutscene_retry.as_ref().unwrap().0,
            "EV_CORLE_0500 start"
        );

        let _ = studio.action(Action::ReleaseCutscene);
        assert!(studio.cutscene_retry.is_none());
        let close = studio.queue.pop_front().unwrap();
        let _ = studio.receive(reply(close), Ok(String::new()));
        assert!(!studio.cutscene && !studio.paused && studio.auto_outfit);
        assert_eq!(studio.layout.selected_scene(), "");

        // A scene the game started keeps the game in charge afterwards.
        let _ = studio.action(Action::AttachCutscene);
        let attach = studio.queue.pop_front().unwrap();
        let _ = studio.receive(reply(attach), Ok("waiting".into()));
        let _ = studio.action(Action::ReleaseCutscene);
        let close = studio.queue.pop_front().unwrap();
        let _ = studio.receive(reply(close), Ok(String::new()));
        assert!(studio.paused && !studio.auto_outfit);
    }

    #[test]
    fn gameplay_preview_uses_the_clip_timeline_and_enables_pose_capture() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        studio.installed = true;
        studio.paused = false;
        studio.character = 0;
        studio.mesh = Studio::default_mesh(0).unwrap().into();
        let clip = "PC0000_Cloud/Neutral00/N_Idle01_1";
        assert!(
            include_str!("../data/gameplay-clips.txt")
                .lines()
                .any(|path| path == clip)
        );

        let _ = studio.action(Action::SelectGameplay(clip));
        let command = studio.queue.pop_back().unwrap();
        assert_eq!(command.action, "load");
        assert_eq!(
            command.args,
            format!("{} /Game/Motion/Player/{clip}.N_Idle01_1", studio.mesh)
        );

        let _ = studio.receive(
            Request {
                id: "42".into(),
                command,
                sent: Instant::now(),
            },
            Ok("0.000000\t2.500000".into()),
        );
        studio.queue.clear();
        assert_eq!(studio.session.as_deref(), Some("42"));
        assert_eq!(studio.duration, 2500);
        assert!(!studio.is_scene);
        assert!(studio.can_save_pose());
    }

    #[test]
    fn changing_tabs_keeps_each_characters_model_and_timeline() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        let first_mesh = studio.mesh.clone();
        studio.model_axes[1] = 40;
        studio.session = Some("test-session".into());
        studio.is_scene = true;
        studio.position = 1120;
        studio.duration = 3200;

        studio.finish_character_tab(2, Some(0), None);
        assert_eq!(
            studio.character_tabs().collect::<Vec<_>>(),
            [(1, "Tifa"), (2, "Cloud")]
        );
        assert_eq!(studio.character, 0);
        assert!(studio.session.is_none());

        studio.finish_character_tab(1, None, Some(2));
        assert_eq!(studio.character_tabs().collect::<Vec<_>>(), [(1, "Tifa")]);
        assert_eq!(studio.mesh, first_mesh);
        assert_eq!(studio.model_axes[1], 40);
        assert_eq!(studio.session.as_deref(), Some("test-session"));
        assert_eq!(studio.position, 1120);
        assert_eq!(studio.duration, 3200);
    }

    #[test]
    fn thumbnail_batch_advances_to_the_next_pose_after_a_load_failure() {
        let folder = tempfile::tempdir().unwrap();
        let (mut studio, _) = Studio::boot(
            Desktop {
                game: folder.path().into(),
                timing_cache: folder.path().into(),
            },
            Bridge::new(folder.path().into()),
            &crate::settings::Preferences::default(),
        );
        let pose = |name: &str| SavedPose {
            name: name.into(),
            path: folder.path().join(format!("{name}.tsv")),
            thumbnail: None,
            modified: None,
        };
        let first = pose("first");
        let second = pose("second");
        studio.thumbnail_batch = Some(ThumbnailBatch {
            pending: [first.clone(), second.clone()].into(),
            mesh: "/Game/Test.Test".into(),
            total: 2,
            saved: 0,
            first_error: None,
        });
        studio.advance_thumbnail_batch();
        let command = studio.queue.pop_front().unwrap();
        assert!(matches!(&command.effect, Effect::Saved(path, true) if path == &first.path));
        let _ = studio.receive(
            Request {
                id: "1".into(),
                command,
                sent: Instant::now(),
            },
            Err("Pose does not match the selected outfit".into()),
        );
        studio.advance_thumbnail_batch();
        assert!(
            matches!(&studio.queue.pop_front().unwrap().effect, Effect::Saved(path, true) if path == &second.path)
        );
        studio.finish_thumbnail(&second.path, Ok(()));
        studio.advance_thumbnail_batch();
        assert!(studio.thumbnail_batch.is_none());
        assert!(studio.notice.contains("Captured 1 of 2 pose thumbnails."));
        assert!(
            studio
                .notice
                .contains("Pose does not match the selected outfit")
        );
    }

    #[test]
    fn a_resting_mouse_does_not_end_a_cutscene_drag() {
        let (short, long) = (Duration::from_millis(60), Duration::from_secs(5));
        assert!(!scrub_ended(short, true, false));
        assert!(!scrub_ended(long, true, true));
        // Arrow keys send no release, so a pause still settles the shot.
        assert!(scrub_ended(long, true, false));
        assert!(scrub_ended(long, false, true));
    }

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
