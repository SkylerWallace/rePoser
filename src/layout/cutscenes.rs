//! The Cutscenes tab, and what the workspace shows during a cutscene.
use super::*;
use iced::widget::{column, row};

const ANYONE: &str = "Anyone";

#[derive(Debug, Clone)]
pub(in super::super) enum CutsceneMessage {
    Search(String),
    Featuring(&'static str),
    Pick(&'static str),
    Find(&'static str),
}

pub(super) struct Cutscenes {
    pub scenes: Vec<Scene>,
    pub visible: Vec<usize>,
    pub revision: u64,
    characters: Vec<&'static str>,
    search: String,
    featuring: &'static str,
    picked: &'static str,
    cast_member: &'static str,
}

impl Cutscenes {
    pub fn new() -> Self {
        let scenes = full_cutscenes();
        let named: BTreeSet<_> = scenes.iter().flat_map(Scene::cast).collect();
        let characters = std::iter::once(ANYONE)
            .chain(CHARACTERS.into_iter().filter(|name| named.contains(name)))
            .chain(
                named
                    .iter()
                    .copied()
                    .filter(|name| !CHARACTERS.contains(name)),
            )
            .collect();
        Self {
            scenes,
            visible: Vec::new(),
            revision: 0,
            characters,
            search: String::new(),
            featuring: ANYONE,
            picked: "",
            cast_member: "",
        }
    }

    pub fn select_cast(&mut self, name: &'static str) {
        self.cast_member = name;
    }

    /// Every word must appear, so "tifa costa 6" narrows by character, place, and chapter.
    pub fn matching(&self) -> Vec<usize> {
        let words = search_words(&self.search);
        self.scenes
            .iter()
            .enumerate()
            .filter(|(_, scene)| {
                (self.featuring == ANYONE || scene.cast().any(|name| name == self.featuring))
                    && words.iter().all(|word| {
                        SceneColumn::CUTSCENE
                            .iter()
                            .filter(|column| {
                                !matches!(column, SceneColumn::Favorite | SceneColumn::Length)
                            })
                            .any(|&column| scene.cell(column).to_lowercase().contains(word))
                    })
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Never leave a hidden row selected, because Play would start it.
    pub fn drop_hidden_pick(&mut self) {
        if !self
            .visible
            .iter()
            .any(|&index| self.scenes[index].name == self.picked)
        {
            self.picked = "";
        }
    }

    pub fn update(&mut self, message: CutsceneMessage) {
        match message {
            CutsceneMessage::Search(value) => self.search = value,
            CutsceneMessage::Featuring(name) => self.featuring = name,
            CutsceneMessage::Pick(name) => self.picked = name,
            CutsceneMessage::Find(name) => {
                self.featuring = name;
                self.search.clear();
            }
        }
    }

    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.name == id)
    }

    /// The scene's cast, and the member the character tab shows.
    fn cast(&self, id: &str) -> (Vec<&'static str>, usize) {
        let cast: Vec<_> = self
            .scene(id)
            .into_iter()
            .flat_map(|scene| scene.cast())
            .collect();
        let selected = cast
            .iter()
            .position(|&name| name == self.cast_member)
            .unwrap_or(0);
        (cast, selected)
    }
}

fn message(message: CutsceneMessage) -> Message {
    Message::Layout(LayoutMessage::Cutscene(message))
}

impl Layout {
    pub(super) fn cutscene_page<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        width: f32,
    ) -> Element<'a, Message> {
        let ready = studio.installed && !studio.busy();
        let list = &self.cutscenes;
        let picked = list.picked;
        let narrow = width < 496.;
        let search = ui
            .text_input(
                "Search by title, character, place, chapter, or ID",
                &list.search,
            )
            .width(Fill)
            .on_input(|value| message(CutsceneMessage::Search(value)))
            .build();
        let featuring = row![
            text("Featuring").size(13),
            Dropdown::new(
                ui.appearance,
                list.characters.clone(),
                Some(list.featuring),
                |name| message(CutsceneMessage::Featuring(name)),
            )
            .menu_height(320)
            .width(160)
            .build(),
        ]
        .spacing(8)
        .align_y(iced::Center);
        let filters: Element<'_, Message> = if narrow {
            column![search, featuring].spacing(6).into()
        } else {
            row![search, featuring]
                .spacing(12)
                .align_y(iced::Center)
                .into()
        };
        let (label, hint, wait) = if picked.is_empty() {
            (
                "Use the Game's Cutscene",
                "Control the cutscene playing in the game now, or the next one it starts.",
                Action::AttachCutscene,
            )
        } else {
            (
                "Wait for It in the Game",
                "Take control when the game reaches this cutscene.",
                Action::SelectCutscene(picked),
            )
        };
        let count = match list.visible.len() {
            1 => "1 cutscene".into(),
            count => format!("{count} cutscenes"),
        };
        // During a cutscene the timeline has the Play button, so the list only offers a change.
        let start: Element<'_, Message> = if studio.cutscene {
            action_button(
                ui,
                "Switch to This Cutscene",
                Action::PlayCutscene(picked),
                ready,
            )
        } else {
            icon_button(
                ui,
                "Play",
                include_bytes!("../icons/play_arrow.svg"),
                Action::PlayCutscene(picked),
                ready && !picked.is_empty(),
                ButtonTone::Important,
            )
        };
        let offered = !studio.cutscene || self.can_switch_cutscene();
        let controls = row![
            offered.then(|| {
                Tooltip::new(ui.appearance, action_button(ui, label, wait, ready), hint).build()
            }),
            iced::widget::space().width(Fill),
            (!narrow).then(|| text(count).size(13)),
            offered.then_some(start),
        ]
        .spacing(12)
        .height(30)
        .align_y(iced::Center);
        column![
            filters,
            self.cutscene_table(ui, studio, width),
            text(
                "Use a separate save. Playing a cutscene swaps the scenery and can move your party."
            )
            .size(13),
            controls,
        ]
        .spacing(8)
        .into()
    }

    /// Whether the picked row is a different scene from the one in charge.
    fn can_switch_cutscene(&self) -> bool {
        !self.cutscenes.picked.is_empty() && self.cutscenes.picked != self.selected
    }

    fn cutscene_table<'a>(
        &'a self,
        ui: UiContext,
        studio: &'a Studio,
        panel_width: f32,
    ) -> Element<'a, Message> {
        let fixed = |column| match column {
            SceneColumn::Chapter => Some(68.),
            SceneColumn::Region => Some(158.),
            SceneColumn::Name => Some(116.),
            SceneColumn::Length => Some(LENGTH_WIDTH),
            SceneColumn::Favorite => Some(FAVORITE_WIDTH),
            SceneColumn::Description | SceneColumn::Cast => None,
        };
        let columns: Vec<_> = self
            .columns
            .visible(TableColumn::Cutscene(SceneColumn::Description), panel_width)
            .into_iter()
            .filter_map(|column| match column {
                TableColumn::Cutscene(column) => Some(column),
                _ => None,
            })
            .collect();
        // Leave room for the titles when more columns are on than fit.
        let total: f32 = columns.iter().filter_map(|&column| fixed(column)).sum();
        let scale = (panel_width * 0.6 / total).min(1.);
        let width = move |column| fixed(column).map_or(Fill, |width| Length::Fixed(width * scale));
        let header = table_header(
            ui,
            columns
                .iter()
                .map(|&column| HeaderCell {
                    column: TableColumn::Cutscene(column),
                    width: width(column),
                    divider: None,
                })
                .collect(),
            TableColumn::Cutscene(self.sort),
            self.descending,
            panel_width,
        );

        let list = &self.cutscenes;
        let current = if !list.picked.is_empty() {
            list.picked
        } else if studio.cutscene {
            self.selected
        } else {
            ""
        };
        let rows = VirtualList::new(
            ui.appearance,
            list.visible.len(),
            list.revision,
            move |index| {
                let scene = &list.scenes[list.visible[index]];
                let cells = Row::with_children(columns.iter().map(|&column| {
                    if column == SceneColumn::Favorite {
                        return favorite_button(
                            ui,
                            &self.favorites,
                            Favorite::Animation(scene.name),
                            FAVORITE_WIDTH * scale,
                        );
                    }
                    let value = if column == SceneColumn::Description {
                        scene.title()
                    } else {
                        scene.cell(column)
                    };
                    container(list_text(value))
                        .width(width(column))
                        .padding([0, 4])
                        .clip(true)
                        .into()
                }))
                .align_y(iced::Center)
                .width(Fill)
                .spacing(4);
                striped_row(
                    ui,
                    cells,
                    index,
                    self.alternating_rows,
                    current == scene.name,
                    Some(message(CutsceneMessage::Pick(scene.name))),
                )
            },
        )
        .row_height(ROW_HEIGHT)
        .reveal(
            list.visible
                .iter()
                .position(|&index| studio.cutscene && list.scenes[index].name == self.selected)
                .map(|row| (list.revision, row)),
        )
        .build();
        let results: Element<'_, _> = if list.visible.is_empty() {
            container(text("No matching cutscenes.")).padding(10).into()
        } else {
            rows
        };
        DataTable::new(header, results)
            .width(Fill)
            .height(Fill)
            .into()
    }

    /// The character tabs, filled with the scene's cast.
    pub(super) fn cast_tabs(&self, ui: UiContext, width: f32) -> Element<'_, Message> {
        use sk_iced::components::{TabBar, TabSizing};

        let (cast, selected) = self.cutscenes.cast(self.selected);
        if cast.is_empty() {
            return iced::widget::space().height(32).into();
        }
        let count = cast.len();
        let width = TabSizing::new().reserved(38.).width(width, count);
        let mut strip = TabBar::new(ui.motion, move |visual, width| {
            studio_tab(ui, visual, width, None, None)
        });
        for (index, name) in cast.into_iter().enumerate() {
            let visual = StudioTabVisual {
                name: name.into(),
                selected: index == selected,
                show_close: false,
                close_hint: "",
            };
            let tab = studio_tab(
                ui,
                &visual,
                width,
                (index != selected).then_some(Action::SelectCast(name)),
                None,
            );
            strip = strip.item(index as u64, tab, visual);
        }
        studio_tab_strip(
            ui,
            strip,
            width,
            (selected as u64, selected, count),
            None,
            "Adding characters isn't available in cutscenes yet",
        )
    }

    pub(super) fn cast_member(&self, ui: UiContext) -> Element<'_, Message> {
        let (cast, selected) = self.cutscenes.cast(self.selected);
        let Some(&name) = cast.get(selected) else {
            return text(if self.selected.is_empty() {
                "The cast appears here once a cutscene starts."
            } else {
                "This cutscene has no named characters."
            })
            .size(13)
            .into();
        };
        column![
            text("Wearing this cutscene's outfit. Changing it isn't available in cutscenes yet.")
                .size(13),
            ui.button(format!("Find Cutscenes with {name}"))
                .on_press(message(CutsceneMessage::Find(name)))
                .build(),
        ]
        .spacing(8)
        .into()
    }

    /// Why the open tool can't act on a cutscene yet.
    pub(super) fn tool_gap(&self) -> Option<&'static str> {
        match self.page {
            Page::Cutscenes => None,
            Page::Animations => Some(
                "Changing a character's animation isn't available in cutscenes yet. Use the timeline below to move through the scene.",
            ),
            Page::SavedPoses | Page::PoseEditor => {
                Some("Posing characters isn't available in cutscenes yet.")
            }
            Page::LightingEditor => Some("Changing the lighting isn't available in cutscenes yet."),
        }
    }
}

/// Why this panel can't act on a cutscene yet. The browser explains each tool itself.
pub(super) fn panel_gap(panel: WorkspacePanel) -> Option<&'static str> {
    match panel {
        WorkspacePanel::Browser => None,
        WorkspacePanel::View => Some(
            "The cutscene controls the camera. Using your own isn't available in cutscenes yet.",
        ),
        WorkspacePanel::Pose => Some("Saving poses isn't available in cutscenes yet."),
        WorkspacePanel::Screenshot => Some("Screenshots aren't available in cutscenes yet."),
    }
}

/// The scene in charge of the workspace, named above every tool.
pub(super) fn scene_heading(scene: &Scene) -> Element<'static, Message> {
    let place = if scene.chapter_text.is_empty() {
        scene.name.to_owned()
    } else {
        format!("Chapter {} · {}", scene.chapter_text, scene.name)
    };
    row![text(scene.title()).size(16), text(place).size(13)]
        .spacing(10)
        .align_y(iced::Center)
        .wrap()
        .into()
}

/// Keeps controls in place, dimmed and unclickable, with the reason on top.
pub(super) fn unavailable<'a>(
    ui: UiContext,
    body: Element<'a, Message>,
    reason: &'static str,
) -> Element<'a, Message> {
    let note = Panel::new(ui.appearance, text(reason).size(13).center())
        .padding(12)
        .build()
        .max_width(360);
    let veil = container(note)
        .padding(PANEL_PADDING)
        .center(Fill)
        .style(move |theme| container::Style {
            background: Some(
                color(ui.appearance.tokens(theme).surface)
                    .scale_alpha(0.78)
                    .into(),
            ),
            ..Default::default()
        });
    iced::widget::stack![body, iced::widget::opaque(veil)]
        .width(Fill)
        .height(Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(layout: &mut Layout, change: CutsceneMessage) {
        layout.update(LayoutMessage::Cutscene(change)).unwrap();
    }

    #[test]
    fn cutscenes_are_found_by_character_with_or_without_other_words() {
        let mut layout = Layout::new();
        let total = layout.cutscenes.scenes.len();
        assert_eq!(layout.cutscenes.visible.len(), total);

        send(&mut layout, CutsceneMessage::Featuring("Tifa"));
        let tifa = layout.cutscenes.visible.len();
        assert!(tifa > 300 && tifa < total);
        assert!(layout.cutscenes.visible.iter().all(|&index| {
            layout.cutscenes.scenes[index]
                .cast()
                .any(|name| name == "Tifa")
        }));
        send(
            &mut layout,
            CutsceneMessage::Search("yuffie 6 fashion".into()),
        );
        assert_eq!(layout.cutscenes.visible.len(), 1);
        assert_eq!(
            layout.cutscenes.scenes[layout.cutscenes.visible[0]].name,
            "EV_CORLE_0500"
        );

        // A supporting character works the same way, and clears the old search.
        send(&mut layout, CutsceneMessage::Find("Marlene"));
        assert!(layout.page == Page::Cutscenes && !layout.cutscenes.visible.is_empty());
        assert!(layout.cutscenes.visible.len() < 20);
        send(&mut layout, CutsceneMessage::Featuring(ANYONE));
        assert_eq!(layout.cutscenes.visible.len(), total);
        assert_eq!(
            layout.cutscenes.characters[..3],
            [ANYONE, "Cloud", "Barret"]
        );
    }

    #[test]
    fn a_pick_is_dropped_once_its_row_is_filtered_out() {
        let mut layout = Layout::new();
        send(&mut layout, CutsceneMessage::Pick("EV_CORLE_0500"));
        send(&mut layout, CutsceneMessage::Featuring("Tifa"));
        assert_eq!(layout.cutscenes.picked, "EV_CORLE_0500");
        send(&mut layout, CutsceneMessage::Featuring("Cloud"));
        assert_eq!(layout.cutscenes.picked, "");
    }

    #[test]
    fn only_a_different_scene_can_be_switched_to() {
        let mut layout = Layout::new();
        layout.select_scene("EV_CORLE_0500");
        assert!(!layout.can_switch_cutscene());
        send(&mut layout, CutsceneMessage::Pick("EV_CORLE_0500"));
        assert!(!layout.can_switch_cutscene());
        send(&mut layout, CutsceneMessage::Pick("EV_MIDGR_6170"));
        assert!(layout.can_switch_cutscene());
    }

    #[test]
    fn cast_tabs_follow_the_scene_and_keep_a_shared_character() {
        let mut cutscenes = Cutscenes::new();
        assert_eq!(cutscenes.cast(""), (vec![], 0));
        cutscenes.select_cast("Aerith");
        assert_eq!(
            cutscenes.cast("EV_CORLE_0500"),
            (vec!["Tifa", "Aerith", "Red XIII", "Yuffie"], 1)
        );
        assert_eq!(cutscenes.cast("EV_MIDGR_6170").1, 1);
        assert_eq!(cutscenes.cast("EV_JUNOE_4601").1, 0);
    }
}
