use crate::{Message as AppMessage, workflow::Studio};
use iced::{
    Element, Fill, Point,
    keyboard::{Key, Modifiers, key::Named},
    widget::{column, row, text},
};
use sk_iced::{
    components::{ButtonTone, Dialog, DialogCommands, Menu, MenuItem, Panel, Popup, UiContext},
    motion::Policy,
};
use std::{collections::BTreeSet, path::PathBuf};

#[derive(Debug, Clone)]
pub enum Message {
    Pointer(Point),
    Modifiers(Modifiers),
    Select(PathBuf),
    Open(PathBuf),
    Close,
    Rename,
    RenameInput(String),
    Delete(bool),
    Favorite,
    Capture,
    Confirm,
}

pub enum DialogState {
    Rename {
        pose: PathBuf,
        name: String,
        error: Option<String>,
    },
    Delete {
        poses: Vec<PathBuf>,
        permanent: bool,
    },
}

#[derive(Default)]
pub struct PoseMenu {
    pub selected: BTreeSet<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub modifiers: Modifiers,
    pub cursor: Point,
    pub popup: Option<Point>,
    pub dialog: Option<DialogState>,
}

impl PoseMenu {
    pub fn select(&mut self, path: PathBuf, visible: &[PathBuf]) {
        let anchor = self
            .anchor
            .as_ref()
            .and_then(|anchor| visible.iter().position(|item| item == anchor));
        if self.modifiers.shift()
            && let Some(start) = anchor
            && let Some(end) = visible.iter().position(|item| item == &path)
        {
            if !self.modifiers.control() {
                self.selected.clear();
            }
            self.selected
                .extend(visible[start.min(end)..=start.max(end)].iter().cloned());
        } else {
            if !self.modifiers.control() {
                self.selected.clear();
            }
            if !self.selected.insert(path.clone()) {
                self.selected.remove(&path);
            }
            self.anchor = Some(path);
        }
    }
}

pub fn event(
    event: iced::Event,
    status: iced::event::Status,
    _: iced::window::Id,
) -> Option<AppMessage> {
    let message = match event {
        iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Message::Pointer(position)
        }
        iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) => {
            Message::Modifiers(modifiers)
        }
        iced::Event::Window(iced::window::Event::Unfocused) => {
            Message::Modifiers(Modifiers::empty())
        }
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: Key::Named(key),
            modifiers,
            repeat: false,
            ..
        }) if status == iced::event::Status::Ignored => {
            use crate::workflow::{Action, SavedNavigation};
            let nav = match (key, modifiers.alt()) {
                (Named::ArrowLeft, true) => SavedNavigation::Back,
                (Named::ArrowRight, true) => SavedNavigation::Forward,
                (Named::ArrowUp, true) => SavedNavigation::Up,
                (Named::F5, false) => SavedNavigation::Refresh,
                (Named::Delete, _) => {
                    return Some(AppMessage::PoseMenu(Message::Delete(modifiers.shift())));
                }
                _ => return None,
            };
            return Some(AppMessage::Action(Action::NavigateSaved(nav)));
        }
        _ => return None,
    };
    Some(AppMessage::PoseMenu(message))
}

pub fn shell<'a>(
    base: Element<'a, AppMessage>,
    ui: UiContext,
    studio: &'a Studio,
) -> Element<'a, AppMessage> {
    let state = &studio.pose_menu;
    let msg = AppMessage::PoseMenu;
    if let Some(dialog) = &state.dialog {
        let (title, description, action, tone): (_, Element<'a, AppMessage>, _, _) = match dialog {
            DialogState::Rename { name, error, .. } => (
                "Rename pose",
                column![
                    ui.text_input("File name", name)
                        .on_input(move |name| msg(Message::RenameInput(name)))
                        .on_submit(msg(Message::Confirm)).build(),
                    error.as_deref().map(|error| text(error).size(13)),
                ]
                    .spacing(5).into(),
                "Rename",
                ButtonTone::Important,
            ),
            DialogState::Delete { poses, permanent } => (
                if *permanent { "Permanently delete poses?" } else { "Move poses to the Recycle Bin?" },
                text(format!("{} selected {} and any companion thumbnails, metadata, and scene files will be {}.",
                    poses.len(), if poses.len() == 1 { "pose" } else { "poses" },
                    if *permanent { "permanently deleted" } else { "moved to the Recycle Bin" })).size(14).into(),
                if *permanent { "Delete permanently" } else { "Move to Recycle Bin" },
                ButtonTone::Warning,
            ),
        };
        let card = Panel::new(
            ui.appearance,
            column![
                text(title).size(18),
                description,
                row![
                    iced::widget::space().width(Fill),
                    ui.button("Cancel").on_press(msg(Message::Close)).build(),
                    ui.button(action)
                        .tone(tone)
                        .on_press(msg(Message::Confirm))
                        .build(),
                ]
                .spacing(8)
            ]
            .spacing(12),
        )
        .width(330)
        .padding(12);
        return Dialog::new(base, card)
            .max_width(330.)
            .on_dismiss(msg(Message::Close))
            .commands(DialogCommands::new().cancel_action(msg(Message::Close)))
            .build();
    }
    let Some(point) = state.popup else {
        return base;
    };
    let item = |label: &'static str, action, enabled: bool| {
        MenuItem::new(ui.appearance, Policy::DISABLED, label)
            .on_press_maybe(enabled.then_some(msg(action)))
            .feedback(false)
    };
    let single = state.selected.len() == 1;
    let can_capture =
        !state.selected.is_empty() && studio.installed && !studio.paused && !studio.busy();
    let options = column![
        item("Rename", Message::Rename, single),
        item("Delete", Message::Delete(false), true),
        item(studio.pose_favorite_label(), Message::Favorite, true),
        item(
            if single {
                "Capture thumbnail"
            } else {
                "Capture thumbnails"
            },
            Message::Capture,
            can_capture
        ),
    ];
    Popup::new(
        base,
        Menu::new(ui.appearance, ui.motion)
            .content(options)
            .width(180),
    )
    .open(true)
    .at(point)
    .max_width(180.)
    .capture_outside(true)
    .dismiss_any_button(true)
    .on_dismiss(msg(Message::Close))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_uses_visible_order_for_shift_and_toggles_with_ctrl() {
        let visible = ["c", "a", "b", "d"].map(PathBuf::from);
        let mut menu = PoseMenu::default();
        menu.select(visible[0].clone(), &visible);
        menu.modifiers = Modifiers::SHIFT;
        menu.select(visible[2].clone(), &visible);
        assert_eq!(menu.selected, visible[..3].iter().cloned().collect());
        menu.modifiers = Modifiers::CTRL;
        menu.select(visible[1].clone(), &visible);
        menu.select(visible[3].clone(), &visible);
        assert_eq!(
            menu.selected,
            ["b", "c", "d"].into_iter().map(PathBuf::from).collect()
        );
    }
}
