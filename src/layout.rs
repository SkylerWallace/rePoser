use super::{
    Message, Studio,
    lighting::{self, Edit as LightingEdit, Preset as LightingPreset},
    workflow::{
        Action, CHARACTERS, DEFAULT_TRACKING, FOV_RANGE, Folder, SavedNavigation, TRACKING_MODES,
    },
};
use iced::{
    Element, Fill, Length, Size,
    widget::{
        Column, Row, button, column, container, pane_grid, responsive, row, scrollable, svg, text,
    },
};
use sk_iced::{
    components::{
        Appearance, Button, ButtonTone, ColumnResize, DataTable, Dialog, DialogCommands, Dropdown,
        FormField, HeaderResize, Panel, ScrollArea, Scrollbar, Slider, SplitLayout, Tab,
        TableHeader, Tooltip, UiContext, VirtualList,
    },
    motion::Policy,
    palette,
    theme::{blend, color},
};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
    sync::OnceLock,
};

mod columns;
mod cutscenes;
mod workspace;
use columns::{ColumnChoices, ColumnMenu, HeaderCell, TableColumn, table_header};
pub(super) use cutscenes::CutsceneMessage;
use workspace::Panel as WorkspacePanel;

const PAGE_GUTTER: u16 = 8;
const ROW_HEIGHT: f32 = 22.;
const PANEL_PADDING: f32 = 10.;
const TITLE_SIDE_PADDING: f32 = 6.;
const TITLE_TOP_PADDING: f32 = 4.;
const BROWSER_TAB_HEIGHT: f32 = 40.;
const CHARACTER_CONTROLS_HEIGHT: f32 = 92.;
const CHARACTER_CARD_PADDING: f32 = 8.;
/// Hidden for now so the clip list can use the row.
const SHOW_INCLUDE_GAPS: bool = false;
const SCREENSHOT_SINGLE_COLUMN_HEIGHT: f32 = 368.;
const FAVORITE_WIDTH: f32 = 76.;
const FAVORITE_MINIMUM: f32 = 68.;
const LENGTH_WIDTH: f32 = 64.;
const LENGTH_MINIMUM: f32 = 52.;
const GAMEPLAY_MINIMUMS: [f32; 4] = [108., 68., LENGTH_MINIMUM, FAVORITE_MINIMUM];
const COLUMN_MINIMUMS: [f32; 5] = [60., 108., 82., LENGTH_MINIMUM, FAVORITE_MINIMUM];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Animations,
    Cutscenes,
    SavedPoses,
    PoseEditor,
    LightingEditor,
}

#[derive(Debug, Clone)]
pub(super) enum LayoutMessage {
    ResizePanel(pane_grid::ResizeEvent, Size),
    DragPanel(pane_grid::DragEvent, Size),
    ResizeColumn(TableColumn, f32, f32),
    ToggleColumn(TableColumn, f32),
    ColumnMenu(TableColumn, iced::Point, f32),
    CloseColumnMenu,
    Scrolled(iced::Vector),
    ResizePoseFavorites(f32),
    Page(Page),
    Search(String),
    AnimationSource(AnimationSource),
    Cutscene(CutsceneMessage),
    Sort(SceneColumn),
    SortGameplay(GameplayColumn),
    SortPose(PoseColumn),
    SavedPoseView(SavedPoseView),
    ToggleFavorite(Favorite),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AnimationSource {
    Character,
    Gameplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SavedPoseView {
    List,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SceneColumn {
    Name,
    Region,
    Chapter,
    Description,
    Cast,
    Length,
    Favorite,
}

impl SceneColumn {
    const TEXT: [Self; 4] = [Self::Chapter, Self::Name, Self::Region, Self::Description];
    const ALL: [Self; 6] = [
        Self::Chapter,
        Self::Name,
        Self::Region,
        Self::Description,
        Self::Length,
        Self::Favorite,
    ];

    const CUTSCENE: [Self; 7] = [
        Self::Chapter,
        Self::Description,
        Self::Cast,
        Self::Region,
        Self::Name,
        Self::Length,
        Self::Favorite,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Cast => "Characters",
            Self::Region => "Region",
            Self::Chapter => "Chapter",
            Self::Description => "Description",
            Self::Length => "Length",
            Self::Favorite => "Favorite",
        }
    }

    fn compare(self, left: &Scene, right: &Scene) -> Ordering {
        match self {
            Self::Name => left.name.cmp(right.name),
            Self::Region => left.region.cmp(right.region),
            Self::Chapter => left.chapter.cmp(&right.chapter),
            Self::Description => left.description.cmp(right.description),
            Self::Cast => left.cast.cmp(right.cast),
            Self::Length => left
                .seconds
                .unwrap_or_default()
                .total_cmp(&right.seconds.unwrap_or_default()),
            Self::Favorite => unreachable!(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GameplayColumn {
    Name,
    Group,
    Description,
    Length,
    Favorite,
}

impl GameplayColumn {
    const ALL: [Self; 5] = [
        Self::Name,
        Self::Group,
        Self::Description,
        Self::Length,
        Self::Favorite,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Animation",
            Self::Group => "Group",
            Self::Description => "Description",
            Self::Length => "Length",
            Self::Favorite => "Favorite",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PoseColumn {
    Name,
    Date,
    Favorite,
}

impl PoseColumn {
    const ALL: [Self; 3] = [Self::Name, Self::Date, Self::Favorite];

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Date => "Date",
            Self::Favorite => "Favorite",
        }
    }
}

struct Scene {
    name: &'static str,
    region: &'static str,
    chapter: u32,
    chapter_text: &'static str,
    description: &'static str,
    cast: &'static str,
    seconds: Option<f32>,
    length: String,
}

impl Scene {
    fn cell(&self, column: SceneColumn) -> &str {
        match column {
            SceneColumn::Name => self.name,
            SceneColumn::Region => self.region,
            SceneColumn::Chapter => self.chapter_text,
            SceneColumn::Description => self.description,
            SceneColumn::Cast => self.cast,
            SceneColumn::Length => &self.length,
            SceneColumn::Favorite => unreachable!(),
        }
    }

    fn title(&self) -> &'static str {
        if self.description.is_empty() {
            self.name
        } else {
            self.description
        }
    }

    fn cast(&self) -> impl Iterator<Item = &'static str> + use<> {
        self.cast.split(", ").filter(|name| !name.is_empty())
    }
}

fn gameplay_cells(clip: &str) -> (&str, &str) {
    let (_, relative) = clip.split_once('/').expect("indexed clip character");
    relative
        .rsplit_once('/')
        .expect("indexed clip group and name")
}

fn gameplay_description(group: &str, name: &str) -> &'static str {
    let battle = group.starts_with("Battle");
    let (prefix, action) = name.split_once('_').unwrap_or_default();
    if !matches!(prefix, "N" | "B") {
        return "";
    }
    let stem = action
        .split(|c: char| c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    let suffix = action[stem.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
    match stem {
        "Idle" if suffix.starts_with("to") => "Idle transition",
        "Idle" if battle => "Combat idle",
        "Idle" if group.starts_with("Mount") => "Mounted idle",
        "Idle" if group.starts_with("Neutral") => "Standing idle",
        "Idle" => "Idle",
        "TalkIdle" => "Conversation idle",
        "WalkF" if battle => "Walk forward in combat",
        "Walk" => "Walk",
        "WalkF" => "Walk forward",
        "WalkB" => "Walk backward",
        "WalkL" => "Walk left",
        "WalkR" => "Walk right",
        "Run" => "Run",
        "RunF" => "Run forward",
        "RunB" => "Run backward",
        "RunL" => "Run left",
        "RunR" => "Run right",
        "Dash" => "Dash",
        "Turn" => "Turn in place",
        "Jump" => "Jump",
        "Fall" => "Fall",
        "Land" => "Land",
        "NAttack" => "Normal attack",
        "NAttackJ" => "Aerial normal attack",
        "MagAttack" => "Cast offensive magic",
        "MagCure" => "Cast healing magic",
        "MagSummon" => "Summon",
        "Guard" => "Guard",
        "Avoid" => "Dodge",
        "DmgF" => "Front hit reaction",
        "DmgB" => "Rear hit reaction",
        "Dmg" => "Hit reaction",
        _ => "",
    }
}

fn character_gameplay_clips(character: &str) -> Vec<&'static str> {
    include_str!("../data/gameplay-clips.txt")
        .lines()
        .filter(|path| path.split_once('_').is_some_and(|(id, _)| id == character))
        .collect()
}

fn gameplay_frames(clip: &str) -> Option<u32> {
    static FRAMES: OnceLock<BTreeMap<&str, u32>> = OnceLock::new();
    FRAMES
        .get_or_init(|| {
            include_str!("../data/gameplay-lengths.tsv")
                .lines()
                .skip(1)
                .filter_map(|row| {
                    let (clip, frames) = row.split_once('\t')?;
                    Some((clip, frames.parse().ok()?))
                })
                .collect()
        })
        .get(clip)
        .copied()
}

fn gameplay_length(clip: &str) -> String {
    gameplay_frames(clip).map_or_else(String::new, |frames| {
        clip_length(frames.saturating_sub(1) as f32 / 30.)
    })
}

/// Clips are short, and their timeline counts seconds.
fn clip_length(seconds: f32) -> String {
    format!("{seconds:.1} s")
}

fn scene_length(seconds: f32) -> String {
    let seconds = seconds.round() as u32;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Each scene's own length and its characters' time on screen.
fn scene_lengths() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    include_str!("../data/scene-lengths.tsv")
        .lines()
        .skip(1)
        .filter_map(|row| {
            let mut cells = row.split('\t');
            Some((cells.next()?, cells.next()?, cells.next()?))
        })
}

fn character_scenes(character: &str) -> Vec<Scene> {
    let packs: BTreeSet<_> = include_str!("../data/scene-packs.tsv")
        .lines()
        .filter_map(|row| row.split_once('\t').map(|(name, _)| name))
        .collect();
    let pattern = format!("_{character}_");
    let scenes: BTreeSet<_> = include_str!("../data/character-clips.txt")
        .lines()
        .filter(|path| path.contains(&pattern) && path.contains("/Motion/"))
        .filter_map(|path| {
            path.split_once("/EV_")?
                .1
                .split_once('/')
                .map(|(suffix, _)| suffix)
        })
        .collect();
    scene_catalog(
        scenes
            .into_iter()
            .filter_map(|suffix| packs.get(format!("EV_{suffix}").as_str()).copied()),
        scene_lengths()
            .filter_map(|(name, _, characters)| {
                let seconds = characters.split(',').find_map(|entry| {
                    let (id, seconds) = entry.split_once('=')?;
                    (id == character).then_some(seconds)
                })?;
                Some((name, seconds.parse().ok()?))
            })
            .collect(),
        clip_length,
    )
}

fn search_words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn full_cutscenes() -> Vec<Scene> {
    scene_catalog(
        include_str!("../data/scene-details.tsv")
            .lines()
            .skip(1)
            .filter_map(|row| row.split_once('\t').map(|(name, _)| name)),
        scene_lengths()
            .filter_map(|(name, seconds, _)| Some((name, seconds.parse().ok()?)))
            .collect(),
        scene_length,
    )
}

fn scene_catalog(
    names: impl Iterator<Item = &'static str>,
    lengths: BTreeMap<&str, f32>,
    format_length: fn(f32) -> String,
) -> Vec<Scene> {
    let details: BTreeMap<_, _> = include_str!("../data/scene-details.tsv")
        .lines()
        .skip(1)
        .filter_map(|row| {
            let mut cells = row.split('\t');
            Some((cells.next()?, (cells.next()?, cells.next()?)))
        })
        .collect();
    let casts: BTreeMap<_, _> = include_str!("../data/cutscene-cast.tsv")
        .lines()
        .filter_map(|row| row.split_once('\t'))
        .collect();
    names
        .filter_map(|name| {
            let suffix = name.strip_prefix("EV_")?;
            let (chapter_text, description) = details.get(name).copied().unwrap_or_default();
            let region = match suffix.split_once('_')?.0 {
                "COMON" => "Shared",
                "MIDGR" => "Midgar",
                "GRASE" => "Grasslands",
                "JUNOE" => "Junon",
                "CORLE" => "Costa del Sol / Corel",
                "GOLDE" => "Gold Saucer",
                "GONGE" => "Gongaga",
                "COSME" => "Cosmo Canyon",
                "NIBLE" => "Nibel",
                code => code,
            };
            let seconds = lengths.get(name).copied();
            Some(Scene {
                name,
                seconds,
                length: seconds.map_or_else(String::new, format_length),
                region,
                chapter_text,
                description,
                cast: casts.get(name).copied().unwrap_or_default(),
                chapter: chapter_text.parse().unwrap_or(u32::MAX),
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub(super) enum Favorite {
    Animation(&'static str),
    Pose(PathBuf),
}

impl Favorite {
    fn key(&self) -> (&'static str, std::borrow::Cow<'_, str>) {
        match self {
            Self::Animation(name) => ("animations", (*name).into()),
            Self::Pose(path) => ("saved_poses", path.to_string_lossy()),
        }
    }
}

#[derive(Default)]
struct Favorites(BTreeMap<String, BTreeSet<String>>);

impl Favorites {
    fn path() -> io::Result<PathBuf> {
        Ok(super::setup::app_data_dir()?.join("favorites.json"))
    }

    fn read(path: &std::path::Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(Self(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    fn contains(&self, group: &str, key: &str) -> bool {
        self.0
            .get(group)
            .is_some_and(|entries| entries.contains(key))
    }

    fn toggle(&mut self, path: &std::path::Path, favorite: &Favorite) -> io::Result<()> {
        self.edit(path, |updated| {
            let (group, key) = favorite.key();
            let entries = updated.0.entry(group.into()).or_default();
            if !entries.remove(key.as_ref()) {
                entries.insert(key.into_owned());
            }
        })
    }

    fn edit(&mut self, path: &std::path::Path, edit: impl FnOnce(&mut Self)) -> io::Result<()> {
        let mut updated = Self::read(path)?;
        edit(&mut updated);
        let directory = path.parent().expect("favorites file has an app directory");
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(file.as_file_mut(), &updated.0)?;
        file.persist(path)?;
        *self = updated;
        Ok(())
    }
}

pub(super) struct Layout {
    page: Page,
    workspace: Option<pane_grid::State<WorkspacePanel>>,
    dragging_panel: Option<pane_grid::Pane>,
    search: String,
    source: AnimationSource,
    cutscenes: cutscenes::Cutscenes,
    gameplay_clips: Vec<&'static str>,
    gameplay_sort: GameplayColumn,
    gameplay_descending: bool,
    gameplay_widths: [f32; 4],
    selected: &'static str,
    sort: SceneColumn,
    descending: bool,
    pose_sort: PoseColumn,
    pose_descending: bool,
    pub alternating_rows: bool,
    saved_pose_view: SavedPoseView,
    favorites: Favorites,
    scenes: Vec<Scene>,
    visible: Vec<usize>,
    list_revision: u64,
    column_widths: [f32; 5],
    columns: ColumnChoices,
    column_menu: Option<ColumnMenu>,
    workspace_scroll: iced::Vector,
    pose_favorite_width: f32,
}

impl Layout {
    pub(super) fn browsing_poses(&self) -> bool {
        self.page == Page::SavedPoses
    }

    pub(super) fn pose_is_favorite(&self, path: &std::path::Path) -> bool {
        self.favorites
            .contains("saved_poses", &path.to_string_lossy())
    }

    pub(super) fn edit_pose_favorites(
        &mut self,
        remove: &[PathBuf],
        add: &[PathBuf],
    ) -> io::Result<()> {
        self.favorites.edit(&Favorites::path()?, |favorites| {
            let poses = favorites.0.entry("saved_poses".into()).or_default();
            for path in remove {
                poses.remove(path.to_string_lossy().as_ref());
            }
            poses.extend(add.iter().map(|path| path.to_string_lossy().into_owned()));
        })
    }

    pub(super) fn editing_pose(&self) -> bool {
        self.page == Page::PoseEditor
    }

    pub(super) fn new() -> Self {
        let mut layout = Self {
            page: Page::Animations,
            workspace: None,
            dragging_panel: None,
            search: String::new(),
            source: AnimationSource::Character,
            cutscenes: cutscenes::Cutscenes::new(),
            gameplay_clips: character_gameplay_clips("PC0002"),
            gameplay_sort: GameplayColumn::Name,
            gameplay_descending: false,
            gameplay_widths: [163., 98., LENGTH_WIDTH, FAVORITE_WIDTH],
            selected: "",
            sort: SceneColumn::Chapter,
            descending: false,
            pose_sort: PoseColumn::Name,
            pose_descending: false,
            alternating_rows: true,
            saved_pose_view: SavedPoseView::List,
            favorites: Favorites::path()
                .and_then(|path| Favorites::read(&path))
                .unwrap_or_default(),
            scenes: character_scenes("PC0002"),
            visible: Vec::new(),
            list_revision: 0,
            column_widths: [76., 119., 126., LENGTH_WIDTH, FAVORITE_WIDTH],
            columns: ColumnChoices::default(),
            column_menu: None,
            workspace_scroll: iced::Vector::ZERO,
            pose_favorite_width: FAVORITE_WIDTH,
        };
        layout.refresh();
        layout.refresh_cutscenes();
        layout
    }

    pub(super) fn set_character(&mut self, id: &str) {
        self.scenes = character_scenes(id);
        self.gameplay_clips = character_gameplay_clips(id);
        self.refresh();
        self.selected = "";
    }

    pub(super) fn selected_scene(&self) -> &'static str {
        self.selected
    }

    pub(super) fn select_scene(&mut self, scene: &'static str) {
        self.selected = scene;
    }

    pub(super) fn select_cast(&mut self, name: &'static str) {
        self.cutscenes.select_cast(name);
    }

    fn refresh_cutscenes(&mut self) {
        let mut visible = self.cutscenes.matching();
        self.sort_scenes(&self.cutscenes.scenes, &mut visible);
        self.cutscenes.visible = visible;
        self.cutscenes.revision += 1;
        self.cutscenes.drop_hidden_pick();
    }

    fn sort_scenes(&self, scenes: &[Scene], visible: &mut [usize]) {
        visible.sort_by(|&a, &b| {
            let (left, right) = (&scenes[a], &scenes[b]);
            let order = if self.sort == SceneColumn::Favorite {
                self.favorites
                    .contains("animations", left.name)
                    .cmp(&self.favorites.contains("animations", right.name))
            } else {
                self.sort.compare(left, right)
            };
            let order = if self.descending {
                order.reverse()
            } else {
                order
            };
            // Scenes without a known length go last in both directions.
            let unknown =
                |scene: &Scene| self.sort == SceneColumn::Length && scene.seconds.is_none();
            unknown(left)
                .cmp(&unknown(right))
                .then(order)
                .then_with(|| left.name.cmp(right.name))
        });
    }

    fn refresh(&mut self) {
        let words = search_words(&self.search);
        if self.source == AnimationSource::Gameplay {
            self.visible = self
                .gameplay_clips
                .iter()
                .enumerate()
                .filter_map(|(index, clip)| {
                    let path = clip.to_ascii_lowercase();
                    let (group, name) = gameplay_cells(clip);
                    let description = gameplay_description(group, name).to_ascii_lowercase();
                    words
                        .iter()
                        .all(|word| {
                            path.contains(word)
                                || description.contains(word)
                                || (word == "combat" && group.starts_with("Battle"))
                        })
                        .then_some(index)
                })
                .collect();
            self.visible.sort_by(|&a, &b| {
                let (left, right) = (self.gameplay_clips[a], self.gameplay_clips[b]);
                let (left_group, left_name) = gameplay_cells(left);
                let (right_group, right_name) = gameplay_cells(right);
                let order = match self.gameplay_sort {
                    GameplayColumn::Name => left_name.cmp(right_name),
                    GameplayColumn::Group => left_group.cmp(right_group),
                    GameplayColumn::Description => gameplay_description(left_group, left_name)
                        .cmp(gameplay_description(right_group, right_name)),
                    GameplayColumn::Length => gameplay_frames(left).cmp(&gameplay_frames(right)),
                    GameplayColumn::Favorite => self
                        .favorites
                        .contains("animations", left)
                        .cmp(&self.favorites.contains("animations", right)),
                };
                let order = if self.gameplay_descending {
                    order.reverse()
                } else {
                    order
                };
                order
                    .then_with(|| left_name.cmp(right_name))
                    .then_with(|| left.cmp(right))
            });
            self.list_revision += 1;
            return;
        }
        let mut visible: Vec<_> = self
            .scenes
            .iter()
            .enumerate()
            .filter_map(|(index, scene)| {
                words
                    .iter()
                    .all(|word| {
                        SceneColumn::TEXT
                            .iter()
                            .any(|&column| scene.cell(column).to_lowercase().contains(word))
                    })
                    .then_some(index)
            })
            .collect();
        self.sort_scenes(&self.scenes, &mut visible);
        self.visible = visible;
        self.list_revision += 1;
    }

    pub(super) fn update(&mut self, message: LayoutMessage) -> io::Result<()> {
        match message {
            LayoutMessage::ResizePanel(event, viewport) => {
                let grid = self
                    .workspace
                    .get_or_insert_with(|| workspace::startup_grid().clone());
                grid.resize(event.split, event.ratio);
                workspace::fit_dividers(grid, viewport);
            }
            LayoutMessage::DragPanel(pane_grid::DragEvent::Dropped { pane, target }, viewport) => {
                self.dragging_panel = None;
                let grid = self
                    .workspace
                    .get_or_insert_with(|| workspace::startup_grid().clone());
                grid.drop(pane, target);
                workspace::fit_dividers(grid, viewport);
            }
            LayoutMessage::DragPanel(pane_grid::DragEvent::Picked { pane }, _) => {
                self.dragging_panel = Some(pane)
            }
            LayoutMessage::DragPanel(pane_grid::DragEvent::Canceled { .. }, _) => {
                self.dragging_panel = None
            }
            LayoutMessage::ResizeColumn(column, width, panel_width) => {
                self.resize_column(column, width, panel_width);
            }
            LayoutMessage::ToggleColumn(column, panel_width) => {
                self.columns.toggle(column, panel_width);
            }
            LayoutMessage::ColumnMenu(list, point, panel_width) => {
                self.open_column_menu(list, point, panel_width);
            }
            LayoutMessage::CloseColumnMenu => {
                if let Some(menu) = &mut self.column_menu {
                    menu.open = false;
                }
            }
            LayoutMessage::Scrolled(offset) => self.workspace_scroll = offset,
            LayoutMessage::ResizePoseFavorites(width) => self.pose_favorite_width = width,
            LayoutMessage::Page(page) => self.page = page,
            LayoutMessage::SavedPoseView(view) => self.saved_pose_view = view,
            LayoutMessage::AnimationSource(source) => {
                if self.source != source {
                    self.source = source;
                    self.search.clear();
                    self.refresh();
                }
            }
            LayoutMessage::Cutscene(change) => {
                let filtered = !matches!(change, CutsceneMessage::Pick(_));
                if matches!(change, CutsceneMessage::Find(_)) {
                    self.page = Page::Cutscenes;
                }
                self.cutscenes.update(change);
                if filtered {
                    self.refresh_cutscenes();
                }
            }
            LayoutMessage::Search(value) => {
                self.search = value;
                self.refresh();
            }
            LayoutMessage::Sort(column) => {
                self.descending = if self.sort == column {
                    !self.descending
                } else {
                    column == SceneColumn::Favorite
                };
                self.sort = column;
                self.refresh();
                self.refresh_cutscenes();
            }
            LayoutMessage::SortGameplay(column) => {
                self.gameplay_descending = if self.gameplay_sort == column {
                    !self.gameplay_descending
                } else {
                    column == GameplayColumn::Favorite
                };
                self.gameplay_sort = column;
                self.refresh();
            }
            LayoutMessage::SortPose(column) => {
                self.pose_descending = if self.pose_sort == column {
                    !self.pose_descending
                } else {
                    column != PoseColumn::Name
                };
                self.pose_sort = column;
            }
            LayoutMessage::ToggleFavorite(favorite) => {
                self.favorites.toggle(&Favorites::path()?, &favorite)?;
                if (self.source == AnimationSource::Gameplay
                    && self.gameplay_sort == GameplayColumn::Favorite)
                    || (self.source != AnimationSource::Gameplay
                        && self.sort == SceneColumn::Favorite)
                {
                    self.refresh();
                }
                if self.sort == SceneColumn::Favorite {
                    self.refresh_cutscenes();
                }
            }
        }
        Ok(())
    }

    pub(super) fn apply_preferences(&mut self, p: &super::settings::Preferences) {
        self.workspace = workspace::decode(&p.panel_layout);
        self.dragging_panel = None;
        self.alternating_rows = p.alternating_rows;
        self.sort = SceneColumn::CUTSCENE
            .into_iter()
            .find(|column| column.label() == p.animation_column)
            .unwrap_or(SceneColumn::Chapter);
        self.descending = p.animation_descending;
        self.pose_sort = PoseColumn::ALL
            .into_iter()
            .find(|column| column.label() == p.pose_column)
            .unwrap_or(PoseColumn::Name);
        self.pose_descending = p.pose_descending;
        self.columns = ColumnChoices::decode(&p.table_columns);
        self.refresh();
        self.refresh_cutscenes();
    }

    pub(super) fn record_preferences(&self, p: &mut super::settings::Preferences) {
        p.animation_column = self.sort.label().into();
        p.animation_descending = self.descending;
        p.pose_column = self.pose_sort.label().into();
        p.pose_descending = self.pose_descending;
        p.table_columns = self.columns.encode();
    }

    pub(super) fn saved_workspace(&self) -> String {
        self.workspace
            .as_ref()
            .map_or_else(String::new, workspace::encode)
    }

    pub(super) fn reset_workspace(&mut self) {
        self.workspace = None;
        self.dragging_panel = None;
    }

    pub(super) fn view<'a>(
        &'a self,
        studio: &'a Studio,
        settings: &'a super::settings::Controls,
    ) -> Element<'a, Message> {
        static TOKENS: OnceLock<sk_iced::theme::Tokens> = OnceLock::new();
        let tokens = *TOKENS.get_or_init(|| palette::from_theme(&super::STUDIO_THEME));
        let appearance = Appearance::fixed(iced::Font::DEFAULT, tokens);
        let policy = Policy::detect();
        let ui = UiContext::new(appearance, policy);
        let base = column![
            activity_header(
                ui,
                studio,
                settings,
                self.cutscenes
                    .scene(self.selected)
                    .filter(|_| studio.cutscene),
            ),
            responsive(move |size| self.workspace(ui, studio, size)),
            (studio.keyboard_camera && !studio.cutscene).then(|| camera_controls_banner(ui)),
        ]
        .height(Fill)
        .into();
        let base = self.column_menu(ui, base);
        if studio.blender_dialog {
            blender_dialog(base, ui)
        } else if self.browsing_poses() {
            super::pose_menu::shell(base, ui, studio)
        } else {
            base
        }
    }

    fn workspace<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        viewport: Size,
    ) -> Element<'a, Message> {
        let grid = self
            .workspace
            .as_ref()
            .unwrap_or_else(|| workspace::startup_grid());
        let (content_viewport, padding) = workspace::content_viewport(grid, viewport);
        let size = workspace::canvas_size(grid, content_viewport, self.workspace.is_none());
        let regions = grid
            .layout()
            .pane_regions(workspace::GAP, workspace::MIN_PANEL_SIZE, size);
        let panes = SplitLayout::new(grid, |pane, panel, _| {
            self.workspace_panel(ui, studio, *panel, regions[&pane].size())
        })
        .width(size.width)
        .height(size.height)
        .spacing(workspace::GAP)
        .min_size(workspace::MIN_PANEL_SIZE)
        .on_resize(2, move |event| {
            Message::Layout(LayoutMessage::ResizePanel(event, viewport))
        })
        .build()
        .on_drag(move |event| Message::Layout(LayoutMessage::DragPanel(event, viewport)))
        .style(workspace::pane_style);
        let panes =
            iced::widget::stack![panes, workspace::snap_preview(self.dragging_panel, regions)]
                .width(size.width)
                .height(size.height);
        let content = container(panes).padding(padding);
        container(
            ScrollArea::new(ui.appearance, content)
                .direction(scrollable::Direction::Both {
                    vertical: workspace_scrollbar().build(),
                    horizontal: workspace_scrollbar().build(),
                })
                .on_scroll(|view| {
                    let offset = view.absolute_offset();
                    Message::Layout(LayoutMessage::Scrolled(iced::Vector::new(
                        offset.x, offset.y,
                    )))
                })
                .width(Fill)
                .height(Fill)
                .build(),
        )
        .padding(PAGE_GUTTER)
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn workspace_panel<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        panel: WorkspacePanel,
        size: Size,
    ) -> pane_grid::Content<'a, Message> {
        use WorkspacePanel::{Browser, Pose, Screenshot, View};
        let controls_width = size.width - workspace::GRIP_WIDTH - 2. * TITLE_SIDE_PADDING;
        let controls: Element<'_, _> = match panel {
            Browser => container(self.browser_tabs(ui, controls_width))
                .width(controls_width)
                .into(),
            View => panel_heading("View", controls_width),
            Pose => panel_heading("Pose", controls_width),
            Screenshot => panel_heading("Screenshot", controls_width),
        };
        let row_height = match panel {
            Browser => BROWSER_TAB_HEIGHT,
            _ => 28.,
        };
        let title = panel_title(ui, controls, row_height);

        let width = size.width - 2. * PANEL_PADDING;
        let body = match panel {
            Browser => self.browser(ui, studio, width),
            View => view_panel(ui, studio),
            Pose => pose_panel(ui, studio, width),
            Screenshot => {
                let height = size.height - row_height - TITLE_TOP_PADDING - 2. * PANEL_PADDING;
                screenshot_panel(ui, studio, height)
            }
        };
        let body = container(body)
            .padding(PANEL_PADDING)
            .width(Fill)
            .height(Fill)
            .clip(true);
        let body = match cutscenes::panel_gap(panel).filter(|_| studio.cutscene) {
            Some(reason) => cutscenes::unavailable(ui, body.into(), reason),
            None => body.into(),
        };
        pane_grid::Content::new(body)
            .title_bar(title)
            .style(move |theme| ui.appearance.tokens(theme).panel(false))
    }

    fn identity<'a>(&self, ui: UiContext, studio: &'a Studio, width: f32) -> Element<'a, Message> {
        let busy = studio.busy();
        let outfit = ui
            .text_input("Unreal object path", &studio.mesh)
            .enabled(!busy)
            .on_input(Message::Mesh)
            .on_submit(Message::Action(Action::ApplyMesh))
            .build();
        let outfits = crate::outfits::rows(&studio.outfits);
        let selected = outfits
            .iter()
            .find(|row| {
                row.paths
                    .iter()
                    .any(|path| path.eq_ignore_ascii_case(studio.mesh.trim()))
            })
            .cloned();
        let options = outfit_options(ui, studio, selected.as_ref());
        let model = Dropdown::new(ui.appearance, outfits, selected, |value| {
            Message::Action(Action::Outfit(value))
        })
        .placeholder("Choose outfit")
        .width(Fill)
        .enabled(!busy)
        .build();
        column![
            row![
                column![
                    text("Character"),
                    choice(
                        ui,
                        &CHARACTERS,
                        CHARACTERS[studio.character],
                        !busy,
                        |value| {
                            Action::Character(
                                CHARACTERS
                                    .iter()
                                    .position(|item| *item == value)
                                    .unwrap_or(2),
                            )
                        }
                    )
                ]
                .spacing(4)
                .width(if width < 428. { 96 } else { 140 }),
                column![
                    text("Character model"),
                    row![model, options].spacing(6).align_y(iced::Center)
                ]
                .spacing(4)
                .width(Fill),
            ]
            .align_y(iced::Alignment::End)
            .spacing(10),
            row![
                outfit,
                action_button(
                    ui,
                    "Refresh Models",
                    Action::Discover,
                    !studio.busy_except_pose_updates()
                ),
            ]
            .spacing(6)
            .align_y(iced::Center),
        ]
        .spacing(6)
        .into()
    }

    fn browser_tabs(&self, ui: UiContext, width: f32) -> Element<'static, Message> {
        Row::with_children(
            [
                (Page::Animations, "Animations", 21),
                (Page::Cutscenes, "Cutscenes", 19),
                (Page::SavedPoses, "Saved Poses", 13),
                (Page::PoseEditor, "Pose Editor", 13),
                (Page::LightingEditor, "Lighting Editor", 16),
            ]
            .map(|(page, label, share)| {
                material_tab(
                    ui,
                    Message::Layout(LayoutMessage::Page(page)),
                    label,
                    self.page == page,
                    // Two-word names wrap in a narrow panel, so one-word names get more room.
                    if width < 440. {
                        Length::FillPortion(share)
                    } else if width < 654. {
                        Fill
                    } else {
                        Length::Fixed(126.)
                    },
                )
            }),
        )
        .spacing(if width < 440. { 1 } else { 6 })
        .into()
    }

    fn browser<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        width: f32,
    ) -> Element<'a, Message> {
        let tool = self.tool(ui, studio, width);
        if !studio.cutscene {
            return tool;
        }
        // The scene's timeline takes the place of the clip timeline, whichever tool is open.
        column![container(tool).height(Fill), transport(ui, studio)]
            .spacing(6)
            .into()
    }

    fn tool<'a>(&'a self, ui: UiContext, studio: &'a Studio, width: f32) -> Element<'a, Message> {
        let tool = match self.page {
            Page::Animations => self.animations(ui, studio, width),
            // The list covers every character, so it takes the character controls' place.
            Page::Cutscenes => return self.cutscene_page(ui, studio, width),
            Page::SavedPoses => saved_poses(ui, studio, self, width),
            Page::PoseEditor => pose_editor(ui, studio),
            Page::LightingEditor => lighting_editor(ui, studio, width),
        };
        let track_width = width - 2.;
        let (tabs, character) = if studio.cutscene {
            (self.cast_tabs(ui, track_width), self.cast_member(ui))
        } else {
            (
                character_tabs(ui, studio, track_width),
                self.identity(ui, studio, track_width - 2. * CHARACTER_CARD_PADDING),
            )
        };
        let tool = container(tool).width(Fill).height(Fill).clip(true);
        let tool = match self.tool_gap().filter(|_| studio.cutscene) {
            Some(reason) => cutscenes::unavailable(ui, tool.into(), reason),
            None => tool.into(),
        };
        let character = container(column![
            container(tabs)
                .width(Fill)
                .style(move |theme| character_tab_track(ui, theme)),
            container(character)
                .padding(CHARACTER_CARD_PADDING)
                .height(CHARACTER_CONTROLS_HEIGHT + 2. * CHARACTER_CARD_PADDING),
        ])
        .padding(1)
        .width(Fill)
        .style(move |theme| ui.appearance.tokens(theme).card(false));
        column![character, tool].spacing(8).into()
    }

    fn animations<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        width: f32,
    ) -> Element<'a, Message> {
        let source = ui
            .segmented()
            .labels(["Character Clips", "Gameplay"])
            .selected(self.source as usize)
            .width(if width < 496. {
                Fill
            } else {
                Length::Fixed(230.)
            })
            .feedback(false)
            .on_select(|index| {
                Message::Layout(LayoutMessage::AnimationSource(match index {
                    0 => AnimationSource::Character,
                    _ => AnimationSource::Gameplay,
                }))
            })
            .build();
        let placeholder = if self.source == AnimationSource::Gameplay {
            "Search gameplay"
        } else {
            "Search clips"
        };
        let search = ui
            .text_input(placeholder, &self.search)
            .width(Fill)
            .on_input(|value| Message::Layout(LayoutMessage::Search(value)))
            .build();
        let table = if self.source == AnimationSource::Gameplay {
            self.gameplay_table(ui, studio, width)
        } else {
            self.clip_table(ui, studio, width)
        };
        let filters: Element<'_, Message> = if width < 496. {
            column![source, search].spacing(6).into()
        } else {
            row![source, search].spacing(6).align_y(iced::Center).into()
        };
        let content = column![filters, table].spacing(6);
        if studio.cutscene {
            return content.into();
        }
        self.animation_transport(ui, studio, content)
    }

    fn gameplay_table<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        panel_width: f32,
    ) -> Element<'a, Message> {
        let columns = self.gameplay_columns(panel_width);
        let header = columns.header(
            ui,
            TableColumn::Gameplay(self.gameplay_sort),
            self.gameplay_descending,
            panel_width,
        );
        let rows = VirtualList::new(
            ui.appearance,
            self.visible.len(),
            self.list_revision,
            move |index| {
                let clip = self.gameplay_clips[self.visible[index]];
                let (group, name) = gameplay_cells(clip);
                let cells = Row::with_children(columns.columns.iter().enumerate().map(
                    |(index, &(column, _))| match column {
                        TableColumn::Gameplay(GameplayColumn::Name) => columns.cell(index, name),
                        TableColumn::Gameplay(GameplayColumn::Group) => columns.cell(index, group),
                        TableColumn::Gameplay(GameplayColumn::Description) => {
                            columns.cell(index, gameplay_description(group, name))
                        }
                        TableColumn::Gameplay(GameplayColumn::Length) => {
                            columns.cell(index, gameplay_length(clip))
                        }
                        _ => favorite_button(
                            ui,
                            &self.favorites,
                            Favorite::Animation(clip),
                            columns.widths[3],
                        ),
                    },
                ))
                .width(Fill)
                .align_y(iced::Center)
                .spacing(4);
                striped_row(
                    ui,
                    cells,
                    index,
                    self.alternating_rows,
                    self.selected == clip,
                    (studio.installed && !studio.paused && !studio.busy())
                        .then_some(Message::Action(Action::SelectGameplay(clip))),
                )
            },
        )
        .row_height(ROW_HEIGHT)
        .build();
        let results: Element<'_, _> = if self.visible.is_empty() {
            container(text("No matching gameplay animations."))
                .padding(10)
                .into()
        } else {
            rows
        };
        DataTable::new(header, results)
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn clip_table<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        panel_width: f32,
    ) -> Element<'a, Message> {
        let columns = self.clip_columns(panel_width);
        let header = columns.header(
            ui,
            TableColumn::Clip(self.sort),
            self.descending,
            panel_width,
        );
        let items = VirtualList::new(
            ui.appearance,
            self.visible.len(),
            self.list_revision,
            move |index| {
                let scene = &self.scenes[self.visible[index]];
                let cells = Row::with_children(columns.columns.iter().enumerate().map(
                    |(index, &(column, _))| match column {
                        TableColumn::Clip(column) if column != SceneColumn::Favorite => {
                            columns.cell(index, scene.cell(column))
                        }
                        _ => favorite_button(
                            ui,
                            &self.favorites,
                            Favorite::Animation(scene.name),
                            columns.widths[4],
                        ),
                    },
                ))
                .align_y(iced::Alignment::Center)
                .width(Fill)
                .spacing(4);
                let action = (studio.installed && !studio.paused && !studio.busy())
                    .then_some(Message::Action(Action::SelectScene(scene.name)));
                striped_row(
                    ui,
                    cells,
                    index,
                    self.alternating_rows,
                    self.selected == scene.name,
                    action,
                )
            },
        )
        .row_height(ROW_HEIGHT)
        .build();
        let results: Element<'_, _> = if self.visible.is_empty() {
            container(text("No matching clips.")).padding(10).into()
        } else {
            items
        };
        DataTable::new(header, results)
            .width(Fill)
            .height(Fill)
            .into()
    }

    fn animation_transport<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        mut content: Column<'a, Message>,
    ) -> Element<'a, Message> {
        let timeline = studio.active && studio.duration > 0 && !studio.busy();
        content = content.push(transport(ui, studio));
        if !studio.jumps.is_empty() && studio.duration > 0 {
            let mut markers = Row::new().height(9).width(Fill);
            let mut previous = 0;
            for position in studio
                .jumps
                .iter()
                .copied()
                .filter(|&position| position < studio.duration)
            {
                let point = (u64::from(position) * 1000 / u64::from(studio.duration)) as u16;
                if point > previous {
                    markers = markers
                        .push(iced::widget::space().width(Length::FillPortion(point - previous)));
                }
                markers = markers.push(
                    text("│")
                        .size(9)
                        .color(iced::Color::from_rgb8(244, 160, 72)),
                );
                previous = point;
            }
            content = content.push(
                markers.push(iced::widget::space().width(Length::FillPortion(1000 - previous))),
            );
        }
        if SHOW_INCLUDE_GAPS {
            content = content.push(check(
                ui,
                "Include gaps",
                studio.full_scene,
                timeline && studio.is_scene,
                Action::FullScene,
            ));
        }
        content.height(Fill).into()
    }
}

fn transport(ui: UiContext, studio: &Studio) -> Column<'_, Message> {
    let busy = studio.busy();
    let timeline = (studio.active || studio.cutscene) && studio.duration > 0 && !busy;
    let position = studio.displayed_position();
    let slider = Slider::new(0..=studio.duration.max(1), position, Message::Seek)
        .with_appearance(ui.appearance)
        .on_release(Message::SeekDone)
        .width(Fill)
        .enabled(timeline);
    let mut time = format!(
        "{:.3} / {:.3} s",
        position as f64 / 1000.,
        studio.duration as f64 / 1000.
    );
    if let Some(original) = studio.original {
        time += &format!(" · {:.3} s in cutscene", original as f64 / 1000.);
        if !studio.in_shot {
            time += " · Character absent";
        }
    }
    let controls = row![
        text(time).size(13).width(Fill),
        icon_button(
            ui,
            if studio.playing { "Pause" } else { "Play" },
            if studio.playing {
                include_bytes!("icons/pause.svg")
            } else {
                include_bytes!("icons/play_arrow.svg")
            },
            Action::PlayPause,
            timeline,
            ButtonTone::Important
        ),
        action_button(ui, "−", Action::Step(false), timeline),
        action_button(ui, "+", Action::Step(true), timeline),
        text("Step (s)").size(13),
        ui.text_input("0.2", &studio.step)
            .width(62)
            .on_input(|value| Message::Action(Action::StepSize(value)))
            .build(),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);
    column![controls, slider].spacing(6)
}

fn panel_title(
    ui: UiContext,
    controls: Element<'_, Message>,
    row_height: f32,
) -> pane_grid::TitleBar<'_, Message> {
    pane_grid::TitleBar::new(workspace::grip(ui.appearance, row_height))
        .controls(controls)
        .always_show_controls()
        .padding(iced::Padding {
            left: TITLE_SIDE_PADDING + workspace::GRIP_WIDTH,
            right: TITLE_SIDE_PADDING,
            top: TITLE_TOP_PADDING,
            bottom: 0.,
        })
}

fn panel_heading(label: &'static str, width: f32) -> Element<'static, Message> {
    container(text(label))
        .width(width)
        .center_y(28)
        .padding([0, 5])
        .into()
}

fn workspace_scrollbar() -> Scrollbar {
    Scrollbar::new()
        .width(4)
        .scroller_width(workspace::SCROLLBAR_WIDTH)
}

fn action_button(
    ui: UiContext,
    label: &'static str,
    action: Action,
    enabled: bool,
) -> Element<'static, Message> {
    ui.button(label)
        .enabled(enabled)
        .on_press(Message::Action(action))
        .build()
}

fn check(
    ui: UiContext,
    label: &'static str,
    checked: bool,
    enabled: bool,
    action: impl Fn(bool) -> Action + 'static,
) -> Element<'static, Message> {
    ui.checkbox(checked)
        .label(label)
        .enabled(enabled)
        .on_toggle(move |value| Message::Action(action(value)))
        .into()
}

fn choice<T>(
    ui: UiContext,
    options: &[T],
    value: T,
    enabled: bool,
    action: impl Fn(T) -> Action + 'static,
) -> Element<'static, Message>
where
    T: Clone + PartialEq + ToString + 'static,
{
    Dropdown::new(ui.appearance, options.to_vec(), Some(value), move |value| {
        Message::Action(action(value))
    })
    .enabled(enabled)
    .width(Fill)
    .build()
}

fn save_folder_row(
    ui: UiContext,
    path: &std::path::Path,
    folder: Folder,
    edit: fn(String) -> Action,
) -> Element<'static, Message> {
    row![
        text("Save to").size(13),
        super::path_input::field(ui, path, move |value| Message::Action(edit(value)), None),
        action_button(ui, "Browse…", Action::Folder(folder), true),
    ]
    .spacing(6)
    .align_y(iced::Alignment::Center)
    .into()
}

pub(super) fn visible_saved_poses<'a>(
    studio: &'a Studio,
    layout: &Layout,
) -> Vec<&'a super::desktop::SavedPose> {
    let query = studio.saved_search.trim().to_lowercase();
    let mut matches: Vec<_> = studio
        .poses
        .iter()
        .filter(|pose| pose.name.to_lowercase().contains(&query))
        .collect();
    let favorite = |pose: &super::desktop::SavedPose| layout.pose_is_favorite(&pose.path);
    matches.sort_by(|left, right| {
        let (column, descending) = if layout.saved_pose_view == SavedPoseView::Grid {
            (PoseColumn::Favorite, true)
        } else {
            (layout.pose_sort, layout.pose_descending)
        };
        let order = match column {
            PoseColumn::Name => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
            PoseColumn::Date => left.modified.cmp(&right.modified),
            PoseColumn::Favorite => favorite(left).cmp(&favorite(right)),
        };
        let order = if descending { order.reverse() } else { order };
        order.then_with(|| left.path.cmp(&right.path))
    });
    matches
}

#[derive(Clone)]
struct StudioTabVisual {
    name: String,
    selected: bool,
    show_close: bool,
    close_hint: &'static str,
}

fn outfit_options<'a>(
    ui: UiContext,
    studio: &'a Studio,
    row: Option<&crate::outfits::OutfitRow>,
) -> Element<'a, Message> {
    use sk_iced::components::Popup;

    let variants = row.filter(|row| row.paths.len() > 1);
    let options = studio
        .selected_outfit()
        .map_or(&[][..], |outfit| outfit.options.as_slice());
    let has_options = variants.is_some() || !options.is_empty();
    let enabled = !studio.busy();
    let anchor = ui
        .button("Outfit options")
        .enabled(has_options && (enabled || studio.outfit_options_open))
        .tone(if studio.outfit_options_open && has_options {
            ButtonTone::Important
        } else {
            ButtonTone::Default
        })
        .on_press(Message::Action(Action::ToggleOutfitOptions))
        .build();

    let mut menu = column![].spacing(6);
    if let Some(variants) = variants {
        menu = menu.push(text("Variant").size(16));
        for (index, path) in variants.paths.iter().enumerate() {
            let Some(outfit) = studio.outfits.iter().find(|outfit| &outfit.path == path) else {
                continue;
            };
            let label = if variants
                .paths
                .iter()
                .filter(|candidate| {
                    studio
                        .outfits
                        .iter()
                        .any(|other| &other.path == *candidate && other.label == outfit.label)
                })
                .count()
                > 1
            {
                format!("{} ({})", outfit.label, index + 1)
            } else {
                outfit.label.clone()
            };
            menu = menu.push(
                ui.button(label)
                    .width(Fill)
                    .tone(if studio.mesh.eq_ignore_ascii_case(path) {
                        ButtonTone::Important
                    } else {
                        ButtonTone::Default
                    })
                    .enabled(enabled)
                    .on_press(Message::Action(Action::OutfitVariant(path.clone())))
                    .build(),
            );
        }
    }
    if !options.is_empty() {
        menu = menu.push(text("Modular options").size(16));
        if !studio.modular_outfit_supported() {
            menu = menu.push(text("Restart Rebirth to load the updated bridge.").size(13));
        }
        let editable = enabled && studio.modular_outfit_supported();
        for option in options {
            let current = studio.outfit_choice(option);
            if option.choices.is_empty() {
                let id = option.id.clone();
                let labels = if matches!(
                    option.slot,
                    crate::outfits::Slot::Attachment(_) | crate::outfits::Slot::ZackDirt
                ) {
                    ["On", "Off"]
                } else {
                    ["Shown", "Hidden"]
                };
                menu = menu.push(
                    row![
                        text(&option.label).size(13).width(Fill),
                        ui.segmented()
                            .labels(labels)
                            .selected(current)
                            .width(112)
                            .enabled(editable)
                            .feedback(false)
                            .on_select(move |value| Message::Action(Action::OutfitOption(
                                id.clone(),
                                value
                            )))
                            .build(),
                    ]
                    .spacing(8)
                    .align_y(iced::Center),
                );
            } else {
                menu = menu.push(text(&option.label).size(13));
                menu = menu.push(
                    Dropdown::new(
                        ui.appearance,
                        option.choices.clone(),
                        option.choices.get(current).cloned(),
                        move |material| {
                            let index = option
                                .choices
                                .iter()
                                .position(|choice| choice == &material)
                                .expect("selected outfit material");
                            Message::Action(Action::OutfitOption(option.id.clone(), index))
                        },
                    )
                    .width(Fill)
                    .enabled(editable)
                    .build(),
                );
            }
        }
    }
    let content = Panel::new(
        ui.appearance,
        container(
            ScrollArea::new(ui.appearance, container(menu).width(Fill).padding(16))
                .width(Fill)
                .height(Length::Shrink)
                .vertical(Scrollbar::embedded().spacing(0))
                .build(),
        )
        .max_height(360),
    )
    .width(Fill);
    Popup::new(anchor, content)
        .max_width(300.)
        .open(studio.outfit_options_open && has_options)
        .policy(ui.motion)
        .on_dismiss(Message::Action(Action::CloseOutfitOptions))
        .into()
}

fn character_tabs(ui: UiContext, studio: &Studio, width: f32) -> Element<'_, Message> {
    use sk_iced::components::{TabBar, TabSizing};

    let count = studio.character_tabs().len();
    let width = TabSizing::new().reserved(38.).width(width, count);
    let current = studio.selected_character_tab();
    let enabled = studio.can_change_character_tabs();
    let mut selected_index = 0;
    let mut strip = TabBar::new(ui.motion, move |visual, width| {
        studio_tab(ui, visual, width, None, None)
    });
    for (index, (id, name)) in studio.character_tabs().enumerate() {
        let selected = current == id;
        if selected {
            selected_index = index;
        }
        let visual = StudioTabVisual {
            name: name.into(),
            selected,
            show_close: count > 1,
            close_hint: "Remove character",
        };
        let tab = studio_tab(
            ui,
            &visual,
            width,
            (enabled && !selected).then_some(Action::SelectCharacterTab(id)),
            (enabled && count > 1).then_some(Action::CloseCharacterTab(id)),
        );
        strip = strip.item(id, tab, visual);
    }
    studio_tab_strip(
        ui,
        strip,
        width,
        (current, selected_index, count),
        enabled.then_some(Action::AddCharacterTab),
        "Add character",
    )
}

fn studio_tab_strip<'a>(
    ui: UiContext,
    strip: sk_iced::components::TabBar<'a, Message, StudioTabVisual>,
    width: f32,
    (current, selected_index, count): (u64, usize, usize),
    add: Option<Action>,
    add_hint: &'static str,
) -> Element<'a, Message> {
    let enabled = add.is_some();
    let add = Button::custom(
        ui.appearance,
        ui.motion,
        button(container(text("+").size(21)).center(28))
            .width(28)
            .height(28)
            .padding(0)
            .on_press_maybe(add.map(Message::Action))
            .style(move |theme, status| {
                let tokens = ui.appearance.tokens(theme);
                button::Style {
                    background: (status == button::Status::Hovered).then(|| {
                        blend(
                            tokens.navigation_background,
                            tokens.text,
                            tokens.opacity_hover,
                        )
                        .into()
                    }),
                    text_color: color(if enabled {
                        tokens.text
                    } else {
                        tokens.secondary
                    }),
                    border: iced::Border {
                        radius: 14.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            }),
    )
    .enabled(enabled);
    let add: Element<'_, _> = add.into();
    let start = selected_index as f32 * (width + 2.);
    let tabs = strip
        .control(Tooltip::new(ui.appearance, add, add_hint).build())
        .overflow(
            current,
            start,
            start + width + if selected_index + 1 == count { 30. } else { 0. },
        )
        .build();
    container(tabs)
        .width(Fill)
        .padding(iced::Padding {
            top: 2.,
            right: 3.,
            left: 3.,
            ..Default::default()
        })
        .into()
}

fn tab_track(ui: UiContext, theme: &iced::Theme) -> container::Style {
    let tokens = ui.appearance.tokens(theme);
    tokens
        .visual
        .tab_bar
        .unwrap_or_default()
        .container_style(tokens.surface())
}

/// Follows the rounded top of the card it sits in.
fn character_tab_track(ui: UiContext, theme: &iced::Theme) -> container::Style {
    let mut track = tab_track(ui, theme);
    let radius = ui.appearance.tokens(theme).card(false).border.radius;
    track.border.radius = iced::border::Radius {
        top_left: (radius.top_left - 1.).max(0.),
        top_right: (radius.top_right - 1.).max(0.),
        bottom_left: 0.,
        bottom_right: 0.,
    };
    track
}

fn studio_tab(
    ui: UiContext,
    visual: &StudioTabVisual,
    width: f32,
    select: Option<Action>,
    close: Option<Action>,
) -> Element<'static, Message> {
    use sk_iced::components::TabSurface;

    let selected = visual.selected;
    let title_width = width - if visual.show_close { 28. } else { 0. };
    let title = Button::custom(
        ui.appearance,
        ui.motion,
        button(container(list_text(visual.name.clone())).clip(true))
            .width(title_width)
            .height(30)
            .padding([5, 10])
            .on_press_maybe(select.map(Message::Action))
            .style(move |theme, _| {
                let tokens = ui.appearance.tokens(theme);
                button::Style {
                    text_color: color(if selected {
                        tokens.text
                    } else {
                        tokens.secondary
                    }),
                    ..Default::default()
                }
            }),
    );
    let title: Element<'_, _> = title.into();
    let content = if visual.show_close {
        let enabled = close.is_some();
        let close = Button::custom(
            ui.appearance,
            ui.motion,
            button(text("×").size(16))
                .width(28)
                .height(30)
                .on_press_maybe(close.map(Message::Action))
                .style(move |theme, status| {
                    let tokens = ui.appearance.tokens(theme);
                    let mut style = tokens.toggle_button(false)(theme, status);
                    style.border.width = 0.;
                    if !matches!(status, button::Status::Hovered | button::Status::Pressed) {
                        style.background = None;
                    }
                    style
                }),
        )
        .enabled(enabled);
        let close: Element<'_, _> = close.into();
        Tab::parts(
            title,
            Tooltip::new(ui.appearance, close, visual.close_hint).build(),
        )
        .build()
    } else {
        title
    };
    TabSurface::new(ui.appearance, content, selected).build()
}

fn saved_poses<'a>(
    ui: UiContext,
    studio: &'a Studio,
    layout: &'a Layout,
    width: f32,
) -> Element<'a, Message> {
    let matches = visible_saved_poses(studio, layout);
    let results = match layout.saved_pose_view {
        SavedPoseView::List => saved_pose_list(ui, studio, layout, matches, width),
        SavedPoseView::Grid => saved_pose_grid(ui, studio, layout, matches, width),
    };
    column![
        folder_navigation(
            ui,
            &studio.saved_folder_draft,
            (
                !studio.saved_back.is_empty(),
                !studio.saved_forward.is_empty(),
                studio.saved_folder.parent().is_some()
            ),
            Action::NavigateSaved,
            Action::SavedFolder,
        ),
        row![
            ui.text_input("Search saved poses", &studio.saved_search)
                .width(Fill)
                .on_input(|value| Message::Action(Action::SavedSearch(value)))
                .build(),
            ui.segmented()
                .labels(["List", "Grid"])
                .selected(usize::from(layout.saved_pose_view == SavedPoseView::Grid))
                .width(112)
                .feedback(false)
                .on_select(|index| Message::Layout(LayoutMessage::SavedPoseView(
                    [SavedPoseView::List, SavedPoseView::Grid][index]
                )))
                .build(),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center),
        results,
    ]
    .spacing(8)
    .height(Fill)
    .into()
}

fn folder_navigation<'a>(
    ui: UiContext,
    draft: &'a std::path::Path,
    (can_back, can_forward, can_up): (bool, bool, bool),
    navigate: impl Fn(SavedNavigation) -> Action,
    edit: impl Fn(String) -> Action + 'a,
) -> Row<'a, Message> {
    let navigate = |action| Message::Action(navigate(action));
    let nav_button = |icon: &'static str, label: &'static str, action, enabled: bool| {
        use sk_iced::animation::feedback::RefreshIcon;
        use sk_iced::components::ButtonLayout;

        let (content, refresh): (Element<'_, Message>, _) = if icon == "↻" {
            (
                iced::widget::Space::new().width(12).height(16).into(),
                RefreshIcon::Center,
            )
        } else {
            (
                text(icon)
                    .font(iced::Font::with_name("Fira Sans"))
                    .size(12)
                    .wrapping(iced::widget::text::Wrapping::None)
                    .into(),
                RefreshIcon::None,
            )
        };
        let size = sk_iced::design::size::SMALL_BUTTON;
        Tooltip::new(
            ui.appearance,
            ui.button("")
                .content(content)
                .layout(ButtonLayout {
                    height: size,
                    width: iced::Length::Fixed(size),
                    padding: [0, 6].into(),
                    center_x: Some(Fill),
                })
                .with_refresh(refresh)
                .enabled(enabled)
                .on_press(navigate(action))
                .build(),
            label,
        )
        .build()
    };
    row![
        nav_button("←", "Back", SavedNavigation::Back, can_back),
        nav_button("→", "Forward", SavedNavigation::Forward, can_forward),
        nav_button("↑", "Up", SavedNavigation::Up, can_up),
        nav_button("↻", "Refresh", SavedNavigation::Refresh, true),
        super::path_input::field(
            ui,
            draft,
            move |value| Message::Action(edit(value)),
            Some(navigate(SavedNavigation::Submit)),
        ),
    ]
    .spacing(6)
    .align_y(iced::Alignment::Center)
}

fn saved_directory<'a>(
    ui: UiContext,
    studio: &Studio,
    path: &'a std::path::Path,
    height: f32,
) -> Element<'a, Message> {
    let selected = studio.saved_selected_directory.as_deref() == Some(path);
    let icon = svg(svg::Handle::from_memory(
        include_bytes!("icons/folder_open.svg").as_slice(),
    ))
    .width(16)
    .height(16)
    .style(move |theme, _| svg::Style {
        color: Some(color(ui.appearance.tokens(theme).text)),
    });
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tile = container(
        row![icon, list_text(name)]
            .spacing(7)
            .align_y(iced::Alignment::Center),
    )
    .padding([0, 6])
    .width(Fill)
    .center_y(height)
    .clip(true)
    .style(move |theme| {
        let tokens = ui.appearance.tokens(theme);
        if height > ROW_HEIGHT {
            tokens.card(selected)
        } else {
            container::Style {
                background: selected.then(|| color(tokens.accent).scale_alpha(0.24).into()),
                ..Default::default()
            }
        }
    });
    iced::widget::mouse_area(tile)
        .interaction(iced::mouse::Interaction::Pointer)
        .on_press(Message::Action(Action::SelectSavedDirectory(
            path.to_owned(),
        )))
        .on_double_click(Message::Action(Action::NavigateSaved(
            SavedNavigation::Open(path.to_owned()),
        )))
        .into()
}

fn saved_pose_list<'a>(
    ui: UiContext,
    studio: &'a Studio,
    layout: &'a Layout,
    matches: Vec<&'a super::desktop::SavedPose>,
    width: f32,
) -> Element<'a, Message> {
    let heading = |column: PoseColumn, width: Length| {
        let indicator = if layout.pose_sort != column {
            ""
        } else if layout.pose_descending {
            " ▾"
        } else {
            " ▴"
        };
        ui.button(format!("{}{indicator}", column.label()))
            .width(width)
            .height(26)
            .padding([2, 4])
            .borderless()
            .on_press(Message::Layout(LayoutMessage::SortPose(column)))
            .build()
    };
    let favorite_maximum = (width - 176.).max(FAVORITE_MINIMUM);
    let favorite_width = layout.pose_favorite_width.min(favorite_maximum);
    let divider = ColumnResize::new(ui.appearance, favorite_width)
        .leading(true)
        .limits(FAVORITE_MINIMUM, favorite_maximum)
        .on_resize(|width| Message::Layout(LayoutMessage::ResizePoseFavorites(width)))
        .build();
    let header = row![
        heading(PoseColumn::Name, Fill),
        heading(PoseColumn::Date, Length::Fixed(88.)),
        row![divider, heading(PoseColumn::Favorite, Fill)]
            .width(favorite_width)
            .align_y(iced::Alignment::Center),
    ]
    .width(Fill)
    .align_y(iced::Alignment::Center)
    .spacing(4)
    .padding(iced::Padding {
        left: 6.,
        right: 22.,
        ..Default::default()
    });
    let directories = &studio.saved_directories;
    let results: Element<'_, _> = if matches.is_empty() && directories.is_empty() {
        container(text("No matching saved poses.").size(13))
            .height(Fill)
            .padding(8)
            .into()
    } else {
        let list = VirtualList::new(
            ui.appearance,
            directories.len() + matches.len(),
            studio.saved_folder_revision,
            move |index| {
                if let Some(path) = directories.get(index) {
                    return saved_directory(ui, studio, path, ROW_HEIGHT);
                }
                let pose = matches[index - directories.len()];
                let cells = row![
                    container(list_text(pose.name.as_str()))
                        .width(Fill)
                        .padding([0, 4])
                        .clip(true),
                    container(list_text(pose.modified.map_or_else(
                        || "—".into(),
                        |time| {
                            chrono::DateTime::<chrono::Local>::from(time)
                                .format("%Y-%m-%d")
                                .to_string()
                        },
                    )))
                    .width(88)
                    .padding([0, 4]),
                    favorite_button(
                        ui,
                        &layout.favorites,
                        Favorite::Pose(pose.path.clone()),
                        favorite_width
                    ),
                ]
                .spacing(4)
                .align_y(iced::Alignment::Center);
                let row = striped_row(
                    ui,
                    cells,
                    index,
                    layout.alternating_rows,
                    studio.pose_menu.selected.contains(&pose.path),
                    Some(Message::PoseMenu(super::pose_menu::Message::Select(
                        pose.path.clone(),
                    ))),
                );
                iced::widget::mouse_area(row)
                    .on_right_press(Message::PoseMenu(super::pose_menu::Message::Open(
                        pose.path.clone(),
                    )))
                    .into()
            },
        )
        .row_height(ROW_HEIGHT)
        .build();
        list
    };
    DataTable::new(header, results)
        .width(Fill)
        .height(Fill)
        .into()
}

fn saved_pose_grid<'a>(
    ui: UiContext,
    studio: &'a Studio,
    layout: &'a Layout,
    matches: Vec<&'a super::desktop::SavedPose>,
    width: f32,
) -> Element<'a, Message> {
    let directories = &studio.saved_directories;
    if matches.is_empty() && directories.is_empty() {
        return container(text("No matching saved poses.").size(13))
            .height(Fill)
            .padding(8)
            .into();
    }
    let columns = ((width - 20.) / 164.).floor().clamp(1., 6.) as usize;
    let tile_row_height = 146.;
    let grid = VirtualList::new(
        ui.appearance,
        (directories.len() + matches.len()).div_ceil(columns),
        studio.saved_folder_revision,
        move |index| {
            let mut tiles = Row::new().spacing(8).width(Fill).height(tile_row_height);
            for cell in 0..columns {
                let index = index * columns + cell;
                let tile: Element<'_, _> = if let Some(path) = directories.get(index) {
                    saved_directory(ui, studio, path, 138.)
                } else if let Some(&pose) = matches.get(index - directories.len()) {
                    let selected = studio.pose_menu.selected.contains(&pose.path);
                    let thumbnail: Element<'_, _> =
                        if let Some(handle) = studio.pose_thumbnail(pose) {
                            iced::widget::image(handle)
                                .width(Fill)
                                .height(Fill)
                                .content_fit(iced::ContentFit::Contain)
                                .into()
                        } else {
                            container(text("No thumbnail").size(12).style(move |theme| {
                                iced::widget::text::Style {
                                    color: Some(color(ui.appearance.tokens(theme).secondary)),
                                }
                            }))
                            .center(Fill)
                            .into()
                        };
                    let content = column![
                        container(thumbnail).width(Fill).height(90).clip(true),
                        container(list_text(pose.name.as_str()))
                            .width(Fill)
                            .center_y(32)
                            .padding(iced::Padding {
                                right: 26.,
                                ..Default::default()
                            })
                            .clip(true),
                    ]
                    .spacing(4);
                    let open = ui
                        .button(pose.name.as_str())
                        .content(content)
                        .width(Fill)
                        .height(138)
                        .padding(6)
                        .style(move |theme, status| {
                            ui.appearance.tokens(theme).toggle_button(selected)(theme, status)
                        })
                        .on_press(Message::PoseMenu(super::pose_menu::Message::Select(
                            pose.path.clone(),
                        )))
                        .build();
                    iced::widget::mouse_area(iced::widget::stack![
                        container(open).width(Fill).clip(true),
                        container(favorite_button(
                            ui,
                            &layout.favorites,
                            Favorite::Pose(pose.path.clone()),
                            26.
                        ))
                        .padding([12, 7])
                        .align_right(Fill)
                        .align_bottom(Fill),
                    ])
                    .on_right_press(Message::PoseMenu(super::pose_menu::Message::Open(
                        pose.path.clone(),
                    )))
                    .into()
                } else {
                    iced::widget::space().into()
                };
                tiles = tiles.push(container(tile).width(Fill).clip(true));
            }
            tiles.into()
        },
    )
    .row_height(tile_row_height)
    .build();
    grid
}

fn pose_editor(ui: UiContext, studio: &Studio) -> Element<'_, Message> {
    let mut editor_view = column![].spacing(8);

    let Some(editor) = &studio.pose_editor else {
        let hint = if studio.active && !studio.editor_supported {
            "Reconnect after updating the rePoser bridge and restarting Rebirth."
        } else if studio.active && studio.in_shot {
            "The bone tree loads from the current preview."
        } else {
            "Load a character, animation frame, or saved pose to browse its bones."
        };
        return editor_view.push(text(hint).size(13)).into();
    };
    let mut visible = vec![false; editor.bones.len()];
    let mut rows = Vec::new();
    for (index, bone) in editor.bones.iter().enumerate() {
        visible[index] = bone
            .parent
            .is_none_or(|parent| visible[parent] && editor.expanded[parent]);
        if visible[index] {
            rows.push(index);
        }
    }
    let alternating_rows = studio.alternating_rows();
    let tree = VirtualList::new(ui.appearance, rows.len(), 0, move |row_index| {
        let index = rows[row_index];
        let bone = &editor.bones[index];
        let branch: Element<'_, _> = if bone.children == 0 {
            iced::widget::Space::new().width(22).into()
        } else {
            ui.button(if editor.expanded[index] { "▾" } else { "▸" })
                .width(22)
                .height(ROW_HEIGHT)
                .padding(0)
                .borderless()
                .on_press(Message::Action(Action::ExpandBone(index)))
                .build()
        };
        row![
            iced::widget::Space::new().width((bone.depth.min(16) * 12) as f32),
            branch,
            striped_row(
                ui,
                container(list_text(bone.name.as_str()))
                    .width(Fill)
                    .clip(true),
                row_index,
                alternating_rows,
                editor.selected == Some(index),
                Some(Message::Action(Action::SelectBone(index)))
            ),
        ]
        .align_y(iced::Alignment::Center)
        .into()
    })
    .row_height(ROW_HEIGHT)
    .build();
    editor_view = editor_view.push(tree);
    if let Some(index) = editor.selected {
        let bone = &editor.bones[index];
        editor_view = editor_view.push(text(format!("{} · Local rotation", bone.name)).size(14));
        let enabled = studio.can_edit_pose();
        for (axis, label) in ["Roll (X-axis)", "Pitch (Y-axis)", "Yaw (Z-axis)"]
            .into_iter()
            .enumerate()
        {
            let angle = bone.angles[axis];
            let slider = Slider::new(-180..=180, angle, move |value| {
                Message::Action(Action::RotateBone(index, axis, value))
            })
            .with_appearance(ui.appearance)
            .width(Fill)
            .enabled(enabled);
            editor_view = editor_view.push(
                FormField::new(
                    ui.appearance,
                    label,
                    row![
                        slider,
                        number_stepper(
                            ui,
                            &bone.angle_text[axis],
                            angle,
                            -180..=180,
                            enabled,
                            move |text| Action::RotateBoneText(index, axis, text),
                            move |value| Action::RotateBone(index, axis, value),
                        ),
                    ]
                    .spacing(7)
                    .align_y(iced::Alignment::Center),
                )
                .label_width(104)
                .build(),
            );
        }
        editor_view = editor_view.push(
            row![
                action_button(ui, "Reset Bone", Action::ResetBone(index, false), enabled),
                action_button(
                    ui,
                    "Reset Branch",
                    Action::ResetBone(index, true),
                    enabled && bone.children > 0
                ),
            ]
            .spacing(8),
        );
    }
    editor_view.height(Fill).into()
}

fn favorite_button(
    ui: UiContext,
    favorites: &Favorites,
    favorite: Favorite,
    width: f32,
) -> Element<'_, Message> {
    let (group, key) = favorite.key();
    let selected = favorites.contains(group, &key);
    let bytes: &'static [u8] = if selected {
        include_bytes!("icons/star.svg")
    } else {
        include_bytes!("icons/star_border.svg")
    };
    let icon = svg(svg::Handle::from_memory(bytes))
        .width(18)
        .height(18)
        .style(move |theme, _| {
            let tokens = ui.appearance.tokens(theme);
            let ink = if selected {
                let important = tokens.visual.important.normal;
                match important.fill {
                    Some(sk_iced::visual::Fill::Solid(ink)) => ink.color(),
                    _ => color(tokens.accent),
                }
            } else {
                color(tokens.secondary)
            };
            svg::Style { color: Some(ink) }
        });
    Button::new(ui.appearance, Policy::DISABLED)
        .icon(icon)
        .width(width)
        .height(ROW_HEIGHT - 2.)
        .padding(0)
        .borderless()
        .style(move |theme, status| {
            let t = ui.appearance.tokens(theme);
            let opacity = match status {
                button::Status::Hovered => t.opacity_hover,
                button::Status::Pressed => t.opacity_pressed,
                _ => 0.,
            };
            button::Style {
                background: Some(
                    color(if selected { t.accent } else { t.text })
                        .scale_alpha(opacity as f32)
                        .into(),
                ),
                ..Default::default()
            }
        })
        .on_press(Message::Layout(LayoutMessage::ToggleFavorite(favorite)))
        .build()
}

fn number_stepper<'a>(
    ui: UiContext,
    text_value: &'a str,
    value: i32,
    range: std::ops::RangeInclusive<i32>,
    enabled: bool,
    edit: impl Fn(String) -> Action + 'a,
    set: impl Fn(i32) -> Action,
) -> Element<'a, Message> {
    let arrow = |label, shape: &'static [u8], next| {
        let icon = svg(svg::Handle::from_memory(shape))
            .width(8)
            .height(6)
            .style(move |theme, _| svg::Style {
                color: Some(color(ui.appearance.tokens(theme).text)),
            });
        ui.button(label)
            .content(container(icon).center(Fill))
            .width(18)
            .height(13)
            .padding(0)
            .style(move |theme, status| {
                let mut style = ui.appearance.tokens(theme).toggle_button(false)(theme, status);
                style.border.radius = 1.5.into();
                style
            })
            .enabled(enabled && range.contains(&next))
            .on_press(Message::Action(set(next)))
            .build()
    };
    let input = ui
        .text_input("", text_value)
        .width(70)
        .padding(iced::Padding {
            right: 22.,
            ..iced::Padding::new(5.)
        })
        .enabled(enabled)
        .on_input(move |text| Message::Action(edit(text)))
        .build();
    let arrows = column![
        arrow("Increase", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 6"><path d="M0 6 4 0 8 6Z"/></svg>"#, value + 1),
        arrow("Decrease", br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 6"><path d="M0 0 8 0 4 6Z"/></svg>"#, value - 1),
    ];
    iced::widget::stack![
        input,
        container(arrows)
            .align_right(Fill)
            .center_y(Fill)
            .padding([0, 1]),
    ]
    .into()
}

fn view_panel(ui: UiContext, studio: &Studio) -> Element<'_, Message> {
    let enabled = studio.active && studio.in_shot && !studio.busy();
    let mut controls = column![
        Tooltip::new(
            ui.appearance,
            FormField::new(
                ui.appearance,
                "Placement",
                choice(
                    ui,
                    &["Above map", "In-game"],
                    if studio.world_placement {
                        "In-game"
                    } else {
                        "Above map"
                    },
                    studio.installed && !studio.busy(),
                    |value| Action::WorldPlacement(value == "In-game"),
                )
            )
            .label_width(88)
            .build(),
            "Choose where the preview appears relative to the map.",
        )
        .build(),
        Tooltip::new(
            ui.appearance,
            FormField::new(
                ui.appearance,
                "Follow",
                choice(
                    ui,
                    &TRACKING_MODES,
                    TRACKING_MODES[studio.tracking],
                    !studio.busy(),
                    |value| {
                        Action::Tracking(
                            TRACKING_MODES
                                .iter()
                                .position(|&item| item == value)
                                .unwrap_or(DEFAULT_TRACKING),
                        )
                    }
                )
            )
            .label_width(88)
            .build(),
            "Choose what the camera tracks. Fixed keeps its aim steady.",
        )
        .build(),
    ]
    .spacing(5);
    let fov = Slider::new(FOV_RANGE, studio.fov, |degrees| {
        Message::Action(Action::FieldOfView(degrees))
    })
    .with_appearance(ui.appearance)
    .width(Fill)
    .enabled(enabled);
    controls = controls.push(
        FormField::new(
            ui.appearance,
            "FOV",
            row![
                fov,
                number_stepper(
                    ui,
                    &studio.fov_text,
                    studio.fov,
                    FOV_RANGE,
                    enabled,
                    Action::FieldOfViewText,
                    Action::FieldOfView
                ),
            ]
            .spacing(7)
            .align_y(iced::Alignment::Center),
        )
        .label_width(88)
        .build(),
    );
    controls = controls.push(
        row![
            check(
                ui,
                "Hide party members",
                studio.hide_party,
                true,
                Action::HideParty
            ),
            check(
                ui,
                "Hide title menu",
                studio.hide_title_menu,
                enabled,
                Action::HideTitleMenu
            ),
        ]
        .spacing(8)
        .wrap(),
    );
    let tabs = row![
        material_tab(
            ui,
            Message::Action(Action::ModelSliders(true)),
            "Model",
            studio.model_sliders,
            Length::Fixed(126.),
        ),
        material_tab(
            ui,
            Message::Action(Action::ModelSliders(false)),
            "Camera",
            !studio.model_sliders,
            Length::Fixed(126.),
        ),
    ]
    .spacing(6);
    let axis_control = |(index, label): (usize, &'static str)| {
        let limit = studio.view_axis_limit(index);
        let axis = Slider::new(-limit..=limit, studio.slider_axes()[index], move |value| {
            Message::Action(Action::Axis(index, value))
        })
        .with_appearance(ui.appearance)
        .width(Fill)
        .enabled(enabled);
        let value = number_stepper(
            ui,
            &studio.axis_text[index],
            studio.slider_axes()[index],
            -limit..=limit,
            enabled,
            move |value| Action::AxisText(index, value),
            |value| Action::Axis(index, value),
        );
        let adjustment = row![axis, value]
            .spacing(7)
            .align_y(iced::Alignment::Center);
        FormField::new(ui.appearance, label, adjustment)
            .label_width(88)
            .build()
    };
    controls = controls.push(tabs);
    for axis in [
        (5, "Roll (X-axis)"),
        (4, "Pitch (Y-axis)"),
        (0, "Yaw (Z-axis)"),
        (1, "X offset"),
        (2, "Y offset"),
        (3, "Z offset"),
    ] {
        controls = controls.push(axis_control(axis));
    }
    let reset = icon_button(
        ui,
        "Reset Values",
        include_bytes!("icons/replay.svg"),
        Action::ResetCamera,
        enabled,
        ButtonTone::Default,
    );
    controls
        .push(
            row![
                check(
                    ui,
                    "Camera controls",
                    studio.keyboard_camera,
                    enabled || studio.keyboard_camera,
                    Action::KeyboardCamera,
                ),
                iced::widget::space().width(Fill),
                reset,
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        )
        .into()
}

fn pose_panel(ui: UiContext, studio: &Studio, width: f32) -> Element<'_, Message> {
    let compact_labels = width < 410.;
    column![
        FormField::new(
            ui.appearance,
            "Pose name",
            ui.text_input("Pose name", &studio.pose_name)
                .on_input(|value| Message::Action(Action::PoseName(value)))
                .build()
        )
        .label_width(74)
        .build(),
        save_folder_row(ui, &studio.pose_folder, Folder::Pose, Action::PoseFolder),
        iced::widget::space().height(Fill),
        row![
            check(
                ui,
                if compact_labels {
                    "Thumbnail"
                } else {
                    "Capture pose thumbnail"
                },
                studio.capture_pose_thumbnail,
                !studio.busy(),
                Action::CapturePoseThumbnail
            ),
            check(
                ui,
                if compact_labels {
                    "Physics"
                } else {
                    "Enable physics"
                },
                studio.physics,
                !studio.busy(),
                Action::Physics
            ),
            iced::widget::space().width(Fill),
            icon_button(
                ui,
                "Save Pose",
                include_bytes!("icons/save.svg"),
                Action::SavePose,
                studio.can_save_pose(),
                ButtonTone::Important,
            ),
        ]
        .spacing(6)
        .align_y(iced::Center),
    ]
    .spacing(7)
    .height(Fill)
    .into()
}

fn lighting_choice(ui: UiContext, studio: &Studio, enabled: bool) -> Element<'static, Message> {
    let editor = &studio.lighting_editor;
    choice(
        ui,
        &editor.options(),
        editor.preset.clone().unwrap_or(LightingPreset::BuiltIn(0)),
        enabled,
        |preset| Action::EditLighting(LightingEdit::Select(preset)),
    )
}

fn lighting_editor(ui: UiContext, studio: &Studio, width: f32) -> Element<'_, Message> {
    use sk_iced::components::{TabBar, TabSizing};

    let editor = &studio.lighting_editor;
    let enabled = !studio.busy();
    let edit = |edit| Message::Action(Action::EditLighting(edit));
    let button =
        |label, change, enabled| action_button(ui, label, Action::EditLighting(change), enabled);
    let count = editor.lights.len();
    let tab_width = TabSizing::new().reserved(38.).width(width, count.max(1));
    let mut tabs = TabBar::new(ui.motion, move |visual, width| {
        studio_tab(ui, visual, width, None, None)
    });
    for index in 0..editor.lights.len() {
        let visual = StudioTabVisual {
            name: format!("Light {}", index + 1),
            selected: index == editor.tab,
            show_close: true,
            close_hint: "Remove light",
        };
        let tab = studio_tab(
            ui,
            &visual,
            tab_width,
            (index != editor.tab).then_some(Action::EditLighting(LightingEdit::Tab(index))),
            enabled.then_some(Action::EditLighting(LightingEdit::Remove(index))),
        );
        tabs = tabs.item(index as u64, tab, visual);
    }
    let tabs = studio_tab_strip(
        ui,
        tabs,
        tab_width,
        (editor.tab as u64, editor.tab, count),
        (enabled && count < lighting::MAX_LIGHTS)
            .then_some(Action::EditLighting(LightingEdit::Add)),
        "Add light",
    );
    let mut navigation = folder_navigation(
        ui,
        &editor.directory_text,
        (
            !editor.back.is_empty(),
            !editor.forward.is_empty(),
            editor.directory.parent().is_some(),
        ),
        |navigation| Action::EditLighting(LightingEdit::Navigate(navigation)),
        |path| Action::EditLighting(LightingEdit::Directory(path)),
    );
    if !editor.subfolders.is_empty() {
        let parent = editor.directory.clone();
        navigation = navigation.push(
            Dropdown::new(
                ui.appearance,
                editor.subfolders.clone(),
                None,
                move |name| {
                    edit(LightingEdit::Navigate(SavedNavigation::Open(
                        parent.join(name),
                    )))
                },
            )
            .placeholder("Subfolders")
            .width(112)
            .build(),
        );
    }

    let mut controls = column![
        FormField::new(
            ui.appearance,
            "Lighting preset",
            lighting_choice(ui, studio, enabled)
        )
        .label_width(116)
        .build(),
        navigation,
        container(tabs)
            .width(Fill)
            .style(move |theme| tab_track(ui, theme)),
    ]
    .spacing(7);
    if let Some(light) = editor.lights.get(editor.tab) {
        let index = editor.tab;
        controls = controls.push(
            FormField::new(
                ui.appearance,
                "Light preset",
                Dropdown::new(
                    ui.appearance,
                    lighting::LIGHT_PRESETS.to_vec(),
                    None,
                    move |preset| edit(LightingEdit::ApplyLightPreset(index, preset)),
                )
                .placeholder("Apply to this light")
                .enabled(enabled)
                .width(Fill)
                .build(),
            )
            .label_width(116)
            .build(),
        );
        let control = |field: usize| -> Element<'_, Message> {
            let (label, range, _) = &lighting::FIELDS[field];
            let value = light.values[field];
            let slider = Slider::new(range.clone(), value, move |value| {
                edit(LightingEdit::Value(index, field, value))
            })
            .with_appearance(ui.appearance)
            .width(Fill)
            .enabled(enabled);
            let adjustment = row![
                slider,
                number_stepper(
                    ui,
                    &light.text[field],
                    value,
                    range.clone(),
                    enabled,
                    move |text| Action::EditLighting(LightingEdit::Text(index, field, text)),
                    move |value| Action::EditLighting(LightingEdit::Value(index, field, value))
                ),
            ]
            .spacing(7)
            .align_y(iced::Center);
            if width < 570. {
                column![text(*label).size(12), adjustment].spacing(1).into()
            } else {
                FormField::new(ui.appearance, *label, adjustment)
                    .label_width(102)
                    .build()
            }
        };
        let slider_column = |fields: [usize; 4]| column(fields.map(control)).spacing(5).width(Fill);
        controls = controls
            .push(row![slider_column([5, 3, 4, 6]), slider_column([1, 0, 2, 7]),].spacing(14));
        controls = controls.push(
            row![
                ui.text_input("Preset name", &editor.name)
                    .width(Fill)
                    .on_input(move |name| edit(LightingEdit::Name(name)))
                    .on_submit_maybe(
                        (enabled && !editor.name.trim().is_empty())
                            .then_some(edit(LightingEdit::Save))
                    )
                    .build(),
                button(
                    "Save lighting set",
                    LightingEdit::Save,
                    enabled && !editor.name.trim().is_empty()
                ),
            ]
            .spacing(6)
            .align_y(iced::Center),
        );
    }
    controls.into()
}

fn screenshot_panel(ui: UiContext, studio: &Studio, height: f32) -> Element<'_, Message> {
    let enabled = !studio.busy();
    // Leave room for both checkboxes, the output folder and the capture actions.
    let single_column = height >= SCREENSHOT_SINGLE_COLUMN_HEIGHT;
    let field = |label: &'static str, dropdown: Element<'static, Message>| {
        column![text(label).size(13), dropdown]
            .spacing(4)
            .width(Fill)
    };
    let capture = field(
        "Capture",
        choice(
            ui,
            &["Portrait", "Shop Silhouette", "Full Game View"],
            if studio.shop_portrait {
                "Shop Silhouette"
            } else if studio.portrait {
                "Portrait"
            } else {
                "Full Game View"
            },
            enabled,
            |value| {
                if value == "Shop Silhouette" {
                    Action::ShopPortrait
                } else {
                    Action::Portrait(value == "Portrait")
                }
            },
        ),
    );
    let upscale = field(
        "Upscale",
        choice(
            ui,
            &["1×", "2×", "4×"],
            match studio.scale {
                1 => "1×",
                4 => "4×",
                _ => "2×",
            },
            enabled,
            |value| {
                Action::Scale(match value {
                    "1×" => 1,
                    "4×" => 4,
                    _ => 2,
                })
            },
        ),
    );
    let quality = field(
        "Quality",
        choice(
            ui,
            &["Current settings", "Max settings"],
            if studio.max_quality {
                "Max settings"
            } else {
                "Current settings"
            },
            enabled,
            |value| Action::MaxQuality(value == "Max settings"),
        ),
    );
    let resolution = field(
        "Output resolution",
        Dropdown::new(
            ui.appearance,
            studio.size_presets(),
            Some(if studio.shop_portrait {
                "512 × 512".into()
            } else {
                studio.output_size.clone()
            }),
            |value| Message::Action(Action::Size(value)),
        )
        .width(Fill)
        .enabled(enabled && !studio.shop_portrait)
        .build(),
    );
    let controls = if single_column {
        column![capture, upscale, quality, resolution]
    } else {
        column![
            row![capture, upscale].spacing(8),
            row![quality, resolution].spacing(8),
        ]
    };
    let blender = if studio.blender_executable().is_some() {
        action_button(
            ui,
            if studio.blender_working {
                "Working…"
            } else {
                "Render in Blender"
            },
            Action::OpenBlenderDialog,
            studio.can_export_blender(),
        )
    } else {
        action_button(
            ui,
            "Choose Blender",
            Action::ChooseBlender,
            !studio.blender_working && enabled,
        )
    };

    controls
        .push(
            row![
                check(
                    ui,
                    "Show frame",
                    studio.show_frame,
                    enabled,
                    Action::ShowFrame
                ),
                check(
                    ui,
                    "Remove background",
                    studio.transparent || studio.shop_portrait,
                    enabled && !studio.shop_portrait,
                    Action::Transparent
                ),
            ]
            .spacing(8),
        )
        .push(save_folder_row(
            ui,
            &studio.screenshot_folder,
            Folder::Screenshot,
            Action::ScreenshotFolder,
        ))
        .push(
            container(
                row![
                    blender,
                    icon_button(
                        ui,
                        "Take Screenshot",
                        include_bytes!("icons/photo_camera.svg"),
                        Action::Screenshot,
                        studio.active && studio.in_shot && enabled,
                        ButtonTone::Important
                    ),
                ]
                .spacing(8)
                .align_y(iced::Center),
            )
            .align_right(Fill),
        )
        .spacing(6)
        .into()
}

fn blender_dialog(base: Element<'_, Message>, ui: UiContext) -> Element<'_, Message> {
    use crate::blender::Output;

    let close = Message::Action(Action::CloseBlenderDialog);
    let card = Panel::new(
        ui.appearance,
        column![
            text("Render in Blender").size(18),
            ui.button("Render Screenshot (.png)")
                .tone(ButtonTone::Important)
                .width(Fill)
                .on_press(Message::Action(Action::BlenderPortrait(Output::Screenshot)))
                .build(),
            ui.button("Save Scene (.blend)")
                .width(Fill)
                .on_press(Message::Action(Action::BlenderPortrait(Output::Scene)))
                .build(),
            container(ui.button("Cancel").on_press(close.clone()).build()).align_right(Fill),
        ]
        .spacing(12),
    )
    .width(300)
    .padding(12);
    Dialog::new(base, card)
        .max_width(300.)
        .on_dismiss(close.clone())
        .commands(DialogCommands::new().cancel_action(close))
        .build()
}

fn list_text<'a>(value: impl iced::widget::text::IntoFragment<'a>) -> iced::widget::Text<'a> {
    text(value)
        .size(12)
        .wrapping(iced::widget::text::Wrapping::None)
}

fn striped_row<'a>(
    ui: UiContext,
    content: impl Into<Element<'a, Message>>,
    index: usize,
    alternating: bool,
    selected: bool,
    message: Option<Message>,
) -> Element<'a, Message> {
    Button::custom(
        ui.appearance,
        Policy::DISABLED,
        button(content)
            .height(ROW_HEIGHT)
            .width(Fill)
            .padding([1, 6])
            .on_press_maybe(message)
            .style(move |theme, status| {
                let t = ui.appearance.tokens(theme);
                let amount = if selected {
                    t.opacity_selected
                } else {
                    match status {
                        button::Status::Hovered => t.opacity_hover,
                        button::Status::Pressed => t.opacity_pressed,
                        _ if alternating && index % 2 == 1 => 0.035,
                        _ => 0.,
                    }
                };
                button::Style {
                    background: Some(
                        blend(t.surface, if selected { t.accent } else { t.text }, amount).into(),
                    ),
                    text_color: color(t.secondary),
                    border: iced::Border {
                        radius: 3.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            }),
    )
    .feedback(false)
    .build()
}

fn icon_button(
    ui: UiContext,
    label: &'static str,
    bytes: &'static [u8],
    action: Action,
    enabled: bool,
    tone: ButtonTone,
) -> Element<'static, Message> {
    let icon = svg(svg::Handle::from_memory(bytes))
        .width(16)
        .height(16)
        .style(move |theme, _| {
            let tokens = ui.appearance.tokens(theme);
            let status = if enabled {
                button::Status::Active
            } else {
                button::Status::Disabled
            };
            let style = if tone == ButtonTone::Important {
                tokens.button(true, false)(theme, status)
            } else {
                tokens.toggle_button(false)(theme, status)
            };
            svg::Style {
                color: Some(style.text_color),
            }
        });
    ui.button(label)
        .content(
            row![icon, text(label).size(13)]
                .spacing(8)
                .align_y(iced::Alignment::Center),
        )
        .tone(tone)
        .enabled(enabled)
        .on_press(Message::Action(action))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_grip_snaps_and_the_new_divider_resizes() {
        use iced::advanced::{Layout as WidgetLayout, Shell, layout::Limits, widget::Tree};
        use iced::{Event, Point, Rectangle, mouse};

        let mut layout = Layout::new();
        let default = workspace::startup_grid();
        let size = workspace::canvas_size(default, Size::new(740., 0.), true);
        let regions = |grid: &pane_grid::State<WorkspacePanel>| {
            grid.layout()
                .pane_regions(workspace::GAP, workspace::MIN_PANEL_SIZE, size)
        };
        let id = |grid: &pane_grid::State<WorkspacePanel>, panel| {
            *grid.iter().find(|(_, value)| **value == panel).unwrap().0
        };
        let browser = id(default, WorkspacePanel::Browser);
        let view = id(default, WorkspacePanel::View);
        let initial = regions(default);
        let target = initial[&browser];
        let from = Point::new(20., initial[&view].y + 18.);
        let to = Point::new(target.width * 0.8, target.center_y());

        let gesture = |layout: &Layout, state: &pane_grid::State<WorkspacePanel>, start, end| {
            let appearance = Appearance::fixed(
                iced::Font::DEFAULT,
                palette::from_theme(&super::super::STUDIO_THEME),
            );
            let ui = UiContext::new(appearance, Policy::detect());
            let pane_regions = regions(state);
            let mut element: Element<'_, Message> = SplitLayout::new(state, |pane, panel, _| {
                let width =
                    pane_regions[&pane].width - workspace::GRIP_WIDTH - 2. * TITLE_SIDE_PADDING;
                let controls = match panel {
                    WorkspacePanel::View => panel_heading("View", width),
                    WorkspacePanel::Browser => container(layout.browser_tabs(ui, width))
                        .width(width)
                        .into(),
                    _ => iced::widget::Space::new().width(0).height(0).into(),
                };
                let row_height = if *panel == WorkspacePanel::Browser {
                    BROWSER_TAB_HEIGHT
                } else {
                    28.
                };
                pane_grid::Content::new(iced::widget::Space::new())
                    .title_bar(panel_title(ui, controls, row_height))
            })
            .spacing(workspace::GAP)
            .min_size(workspace::MIN_PANEL_SIZE)
            .on_resize(2, |event| {
                Message::Layout(LayoutMessage::ResizePanel(event, size))
            })
            .build()
            .on_drag(|event| Message::Layout(LayoutMessage::DragPanel(event, size)))
            .into();
            let renderer = iced::Renderer::new(iced::Font::DEFAULT, 13.0.into());
            let mut tree = Tree::new(&element);
            let node =
                element
                    .as_widget_mut()
                    .layout(&mut tree, &renderer, &Limits::new(size, size));
            let mut messages = Vec::new();
            let mut clipboard = iced::advanced::clipboard::Null;
            for (event, point) in [
                (mouse::Event::ButtonPressed(mouse::Button::Left), start),
                (mouse::Event::CursorMoved { position: end }, end),
                (mouse::Event::ButtonReleased(mouse::Button::Left), end),
            ] {
                element.as_widget_mut().update(
                    &mut tree,
                    &Event::Mouse(event),
                    WidgetLayout::new(&node),
                    mouse::Cursor::Available(point),
                    &renderer,
                    &mut clipboard,
                    &mut Shell::new(&mut messages),
                    &Rectangle::with_size(size),
                );
            }
            messages
        };

        let browser_tab = Point::new(60., target.y + 24.);
        let click = gesture(&layout, default, browser_tab, browser_tab);
        assert!(matches!(
            click.as_slice(),
            [Message::Layout(LayoutMessage::Page(Page::Animations))]
        ));
        let from_browser_grip = gesture(&layout, default, Point::new(20., browser_tab.y), from);
        assert!(from_browser_grip.iter().any(|message| matches!(
            message,
            Message::Layout(LayoutMessage::DragPanel(pane_grid::DragEvent::Picked { pane }, ..)) if *pane == browser
        )));

        let view_heading = Point::new(60., from.y);
        assert!(gesture(&layout, default, view_heading, view_heading).is_empty());
        let drag = gesture(&layout, default, from, to);
        assert!(
            drag.iter().any(|message| matches!(
                message,
                Message::Layout(LayoutMessage::DragPanel(
                    pane_grid::DragEvent::Dropped { .. },
                    ..
                ))
            )),
            "{drag:?} from {from:?} to {to:?}"
        );
        for message in drag {
            if let Message::Layout(message) = message {
                layout.update(message).unwrap();
            }
        }
        let grid = layout.workspace.as_ref().unwrap();
        let snapped = regions(grid);
        assert_eq!(grid.len(), 4);
        assert_eq!(snapped[&browser].y, snapped[&view].y);
        assert_eq!(
            snapped[&browser].x + snapped[&browser].width + workspace::GAP,
            snapped[&view].x
        );

        let start = Point::new(
            snapped[&view].x - workspace::GAP / 2.,
            snapped[&view].center_y(),
        );
        let resize = gesture(&layout, grid, start, Point::new(start.x + 65., start.y));
        for message in resize {
            if let Message::Layout(message) = message {
                layout.update(message).unwrap();
            }
        }
        let resized = regions(layout.workspace.as_ref().unwrap());
        assert!(resized[&browser].width > snapped[&browser].width);
        assert_eq!(
            resized[&browser].width + resized[&view].width + workspace::GAP,
            target.width
        );
    }

    #[test]
    fn favorites_persist_and_toggle_independently() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("favorites.json");
        let animation = Favorite::Animation("EV_COMON_001");
        let pose = Favorite::Pose(PathBuf::from("EV_COMON_001"));

        let mut favorites = Favorites::read(&path).unwrap();
        favorites.toggle(&path, &animation).unwrap();
        favorites.toggle(&path, &pose).unwrap();

        let mut favorites = Favorites::read(&path).unwrap();
        assert!(favorites.contains("animations", "EV_COMON_001"));
        assert!(favorites.contains("saved_poses", "EV_COMON_001"));
        favorites.toggle(&path, &animation).unwrap();

        let favorites = Favorites::read(&path).unwrap();
        assert!(!favorites.contains("animations", "EV_COMON_001"));
        assert!(favorites.contains("saved_poses", "EV_COMON_001"));
    }

    #[test]
    fn full_cutscenes_ignore_character_filter_and_share_scene_metadata_and_favorites() {
        let mut layout = Layout::new();
        layout.set_character("NO_CLIPS");
        assert!(layout.visible.is_empty());
        let count = include_str!("../data/scene-details.tsv")
            .lines()
            .skip(1)
            .count();
        assert_eq!(layout.cutscenes.visible.len(), count);
        let first = |layout: &Layout| layout.cutscenes.scenes[layout.cutscenes.visible[0]].name;
        layout
            .update(LayoutMessage::Cutscene(CutsceneMessage::Search(
                "CoStA 6 Fashion EV_CORLE_0500".into(),
            )))
            .unwrap();
        assert_eq!(layout.cutscenes.visible.len(), 1);
        let scene = &layout.cutscenes.scenes[layout.cutscenes.visible[0]];
        assert_eq!(scene.region, "Costa del Sol / Corel");
        assert_eq!(scene.chapter, 6);
        assert_eq!(scene.title(), "Costa del Amor Fashion Show");
        let id = scene.name;
        layout
            .update(LayoutMessage::Cutscene(CutsceneMessage::Search(
                String::new(),
            )))
            .unwrap();
        layout.favorites = Favorites::default();
        layout
            .favorites
            .0
            .entry("animations".into())
            .or_default()
            .insert(id.to_owned());
        layout
            .update(LayoutMessage::Sort(SceneColumn::Favorite))
            .unwrap();
        assert_eq!(first(&layout), id);
        layout.set_character("PC0002");
        assert_eq!(layout.cutscenes.visible.len(), count);
        assert_eq!(layout.scenes[layout.visible[0]].name, id);
    }

    #[test]
    fn gameplay_descriptions_use_group_context_and_skip_ambiguous_abilities() {
        let mut layout = Layout::new();
        layout.gameplay_clips = vec![
            "PC0000_Cloud/Neutral00/N_Idle01_1",
            "PC0000_Cloud/Battle00/B_Idle01_1",
            "PC0000_Cloud/Battle00/B_Ability01_0",
            "PC0000_Cloud/Battle00/B_WalkF01_1",
        ];
        assert_eq!(
            gameplay_description("Neutral00", "N_Idle01_1"),
            "Standing idle"
        );
        assert_eq!(
            gameplay_description("Battle00", "B_Idle01_1"),
            "Combat idle"
        );
        assert_eq!(gameplay_description("Battle00", "B_Ability01_0"), "");
        layout
            .update(LayoutMessage::AnimationSource(AnimationSource::Gameplay))
            .unwrap();
        layout
            .update(LayoutMessage::SortGameplay(GameplayColumn::Description))
            .unwrap();
        assert_eq!(layout.visible, [2, 1, 0, 3]);
        layout
            .update(LayoutMessage::Search("combat forward".into()))
            .unwrap();
        assert_eq!(layout.visible, [3]);
    }

    #[test]
    fn gameplay_sort_uses_displayed_columns_and_keeps_cutscene_sort() {
        let mut layout = Layout::new();
        layout.gameplay_clips = vec![
            "PC0000_Cloud/Battle00/B_Idle",
            "PC0000_Cloud/Neutral00/A_Idle",
            "PC0000_Cloud/Battle01/C_Attack",
        ];
        layout.favorites = Favorites::default();
        layout
            .favorites
            .0
            .entry("animations".into())
            .or_default()
            .insert(layout.gameplay_clips[2].into());

        layout
            .update(LayoutMessage::AnimationSource(AnimationSource::Gameplay))
            .unwrap();
        assert_eq!(layout.visible, [1, 0, 2]);
        layout
            .update(LayoutMessage::SortGameplay(GameplayColumn::Group))
            .unwrap();
        assert_eq!(layout.visible, [0, 2, 1]);
        layout
            .update(LayoutMessage::SortGameplay(GameplayColumn::Group))
            .unwrap();
        assert_eq!(layout.visible, [1, 2, 0]);
        layout
            .update(LayoutMessage::SortGameplay(GameplayColumn::Favorite))
            .unwrap();
        assert_eq!(layout.visible, [2, 1, 0]);
        assert_eq!(layout.sort, SceneColumn::Chapter);
        assert!(!layout.descending);
    }

    #[test]
    fn lengths_are_shown_and_sorted_with_unknown_ones_last() {
        let mut layout = Layout::new();
        let scene = |scenes: &[Scene], id: &str| {
            let scene = scenes.iter().find(|scene| scene.name == id).unwrap();
            (scene.seconds, scene.length.clone())
        };
        assert_eq!(
            scene(&layout.cutscenes.scenes, "EV_MIDGR_6170"),
            (Some(179.233), "2:59".into())
        );
        assert!(
            layout
                .cutscenes
                .scenes
                .iter()
                .all(|scene| scene.seconds.is_some())
        );
        // A character's clip lasts only while they are on screen.
        let (seconds, text) = scene(&layout.scenes, "EV_CORLE_0500");
        assert!(seconds.is_some_and(|seconds| seconds > 0. && seconds <= 50.1));
        assert!(text.ends_with(" s"));

        for _ in 0..2 {
            layout
                .update(LayoutMessage::Sort(SceneColumn::Length))
                .unwrap();
            let sorted: Vec<_> = layout
                .visible
                .iter()
                .map(|&index| layout.scenes[index].seconds)
                .collect();
            let known = sorted.iter().take_while(|length| length.is_some()).count();
            assert!(sorted[known..].iter().all(Option::is_none));
            assert!(
                sorted[..known]
                    .is_sorted_by(|a, b| { if layout.descending { a >= b } else { a <= b } })
            );
        }

        assert!(
            include_str!("../data/gameplay-clips.txt")
                .lines()
                .all(|clip| gameplay_frames(clip).is_some())
        );
        assert_eq!(
            gameplay_length("PC0000_Cloud/Battle00/B_AAttack01_0"),
            "0.2 s"
        );
        assert_eq!(gameplay_length("missing"), "");
    }
}

fn material_tab(
    ui: UiContext,
    message: Message,
    label: &'static str,
    selected: bool,
    width: Length,
) -> Element<'static, Message> {
    let indicator = container(iced::widget::space().width(Fill).height(3)).style(move |theme| {
        container::Style {
            background: selected.then(|| color(ui.appearance.tokens(theme).accent).into()),
            ..Default::default()
        }
    });
    let content = column![
        container(text(label).size(13)).center_x(Fill).center_y(37),
        indicator,
    ]
    .width(width);
    let tab = button(content)
        .padding(0)
        .on_press(message)
        .style(move |theme, status| {
            let t = ui.appearance.tokens(theme);
            button::Style {
                background: match status {
                    button::Status::Hovered => {
                        Some(blend(t.surface, t.text, t.opacity_hover).into())
                    }
                    button::Status::Pressed => {
                        Some(blend(t.surface, t.text, t.opacity_pressed).into())
                    }
                    _ => None,
                },
                text_color: color(if selected { t.accent } else { t.secondary }),
                ..Default::default()
            }
        });
    Tab::custom(Button::custom(ui.appearance, Policy::DISABLED, tab).feedback(false)).build()
}

fn camera_controls_banner(ui: UiContext) -> Element<'static, Message> {
    let guide = column![
        text("Keyboard   WASD move · Space/Ctrl up/down · IJKL rotate · Q/E roll · Esc turn off")
            .size(12),
        text(
            "Controller   Left stick move · D-pad fine movement · Right stick look · LT/RT down/up"
        )
        .size(12),
    ]
    .spacing(3);
    container(Panel::new(ui.appearance, guide).padding(8).width(Fill))
        .padding(iced::Padding {
            top: 0.,
            ..iced::Padding::from(PAGE_GUTTER)
        })
        .width(Fill)
        .into()
}

fn activity_header<'a>(
    ui: UiContext,
    studio: &'a Studio,
    settings: &'a super::settings::Controls,
    scene: Option<&Scene>,
) -> Element<'a, Message> {
    let status = studio.activity();
    let track: Element<'_, Message> = if status.is_some() {
        let phase = if ui.motion.enabled() {
            studio.progress_phase()
        } else {
            750
        };
        let before = phase.min(3000 - phase);
        let after = 1500 - before;
        let segment = container(iced::widget::space().width(Fill).height(4))
            .width(Length::FillPortion(500))
            .style(move |theme| container::Style {
                background: Some(color(ui.appearance.tokens(theme).accent).into()),
                ..Default::default()
            });
        let mut track = row![].width(Fill);
        if before > 0 {
            track = track.push(iced::widget::space().width(Length::FillPortion(before)));
        }
        track = track.push(segment);
        if after > 0 {
            track = track.push(iced::widget::space().width(Length::FillPortion(after)));
        }
        container(track)
            .width(Fill)
            .style(move |theme| container::Style {
                background: Some(color(ui.appearance.tokens(theme).border).into()),
                ..Default::default()
            })
            .into()
    } else {
        iced::widget::space().height(4).into()
    };
    let preview_toggle = if studio.cutscene {
        action_button(ui, "End Cutscene", Action::ReleaseCutscene, !studio.busy())
    } else {
        ui.button(if studio.paused {
            "Resume rePoser"
        } else {
            "Pause rePoser"
        })
        .tone(if studio.paused {
            ButtonTone::Important
        } else {
            ButtonTone::Warning
        })
        .enabled(!studio.busy_except_pose_updates() && (studio.paused || studio.active))
        .on_press(Message::ToggleStudioPause)
        .build()
    };
    let status = row![
        column![
            scene.map(cutscenes::scene_heading),
            text(status.unwrap_or(&studio.notice)).size(13),
        ]
        .spacing(2)
        .width(Fill),
        preview_toggle,
        settings.button(ui),
    ]
    .spacing(12)
    .align_y(iced::Alignment::Center);
    container(column![status, track].spacing(5))
        .padding(iced::Padding {
            bottom: 6.,
            ..iced::Padding::from(PAGE_GUTTER)
        })
        .width(Fill)
        .into()
}
