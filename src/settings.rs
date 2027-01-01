use std::{fmt::Write, fs, io, path::PathBuf};

use crate::{desktop, updates, workflow};

macro_rules! preferences {
    ($($field:ident: $ty:ty = $default:expr),* $(,)?) => {
        #[derive(Clone, PartialEq)]
        pub(super) struct Preferences {
            $(pub $field: $ty,)*
        }

        impl Default for Preferences {
            fn default() -> Self {
                Self { $($field: $default,)* }
            }
        }

        impl Preferences {
            fn decode(data: &str) -> Self {
                let mut preferences = Self::default();
                for (key, value) in data.lines().filter_map(|line| line.split_once('=')) {
                    match key.trim() {
                        $(stringify!($field) => read_value(&mut preferences.$field, value),)*
                        _ => {}
                    }
                }
                preferences.startup_width = preferences.startup_width.clamp(MIN_WIDTH, MAX_WIDTH);
                if preferences.follow >= workflow::TRACKING_MODES.len() {
                    preferences.follow = workflow::DEFAULT_TRACKING;
                }
                if preferences.lighting >= workflow::LIGHTING.len() {
                    preferences.lighting = 0;
                }
                if !matches!(preferences.upscale, 1 | 2 | 4) {
                    preferences.upscale = 2;
                }
                preferences
            }

            fn encode(&self) -> String {
                let mut data = String::from("[rePoser]\n");
                $(writeln!(data, "{}={}", stringify!($field), self.$field).unwrap();)*
                data
            }
        }
    };
}

fn read_value<T: std::str::FromStr>(field: &mut T, value: &str) {
    if let Ok(parsed) = value.parse() {
        *field = parsed;
    }
}

pub(super) const MIN_WIDTH: u32 = crate::MIN_WINDOW_WIDTH as u32;
pub(super) const MAX_WIDTH: u32 = 7680;

preferences! {
    always_on_top: bool = true,
    update_mode: updates::Mode = updates::Mode::default(),
    startup_width: u32 = crate::STUDIO_WIDTH as u32,
    panel_layout: String = String::new(),
    confirm_delete: bool = true,
    alternating_rows: bool = true,
    animation_column: String = "Chapter".into(),
    animation_descending: bool = false,
    pose_column: String = "Name".into(),
    pose_descending: bool = false,
    table_columns: String = String::new(),
    saved_poses_directory: String = String::new(),
    world_placement: bool = false,
    follow: usize = workflow::DEFAULT_TRACKING,
    capture_pose_thumbnail: bool = true,
    physics: bool = true,
    portrait: bool = true,
    shop_portrait: bool = false,
    lighting: usize = 0,
    lighting_directory: String = String::new(),
    lighting_file: String = String::new(),
    upscale: u32 = 2,
    max_quality: bool = false,
    show_frame: bool = true,
    remove_background: bool = true,
    screenshot_directory: String = String::new(),
    blender_executable: String = String::new(),
    remake_directory: String = String::new(),
    revelations_directory: String = String::new(),
}

impl Preferences {
    fn path() -> io::Result<PathBuf> {
        Ok(desktop::documents_folder()?
            .join(crate::APP_NAME)
            .join("rePoser.ini"))
    }

    pub fn load() -> io::Result<Self> {
        match fs::read_to_string(Self::path()?) {
            Ok(data) => Ok(Self::decode(data.trim_start_matches('\u{feff}'))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        use std::io::Write as _;
        let path = Self::path()?;
        let folder = path.parent().expect("settings folder");
        fs::create_dir_all(folder)?;
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(self.encode().as_bytes())?;
        file.persist(path)?;
        Ok(())
    }

    pub fn level(&self) -> iced::window::Level {
        if self.always_on_top {
            iced::window::Level::AlwaysOnTop
        } else {
            iced::window::Level::Normal
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Change {
    Toggle,
    Close,
    AlwaysOnTop(bool),
    Width(String),
    ConfirmDelete(bool),
    AlternatingRows(bool),
    UpdateMode(updates::Mode),
    ResetLayout,
    Restore,
}

pub(super) struct Controls {
    pub preferences: Preferences,
    pub open: bool,
    pub width: String,
    pub updates: updates::Controls,
}

impl Controls {
    pub fn new(preferences: Preferences) -> Self {
        Self {
            width: preferences.startup_width.to_string(),
            preferences,
            open: false,
            updates: updates::Controls::default(),
        }
    }

    pub fn button(&self, ui: sk_iced::components::UiContext) -> iced::Element<'_, crate::Message> {
        use crate::Message;
        use iced::{
            Fill,
            widget::{column, container, image, row, svg, text},
        };
        use sk_iced::components::{
            ButtonTone, Dropdown, Panel, Popup, SettingsCard, Surface, SurfaceRole,
        };
        let switch = |label, checked, change: fn(bool) -> Change| {
            let control = row![
                text(if checked { "On" } else { "Off" }).size(12).width(24),
                ui.toggle_switch(checked)
                    .on_toggle(move |value| Message::Settings(change(value))),
            ]
            .spacing(6)
            .align_y(iced::Center);
            SettingsCard::new(ui.appearance, label, control).padding(10.)
        };
        let p = &self.preferences;
        let body = column![
            text("Settings").size(16),
            switch("Always on top", p.always_on_top, Change::AlwaysOnTop),
            SettingsCard::new(
                ui.appearance,
                "Startup width",
                row![
                    ui.text_input("720", &self.width)
                        .width(58)
                        .on_input(|value| Message::Settings(Change::Width(value)))
                        .build(),
                    text("px").size(12),
                ]
                .spacing(5)
                .align_y(iced::Center)
            )
            .description("Applies the next time rePoser opens.")
            .padding(10.),
            switch(
                "Confirm pose deletion",
                p.confirm_delete,
                Change::ConfirmDelete
            ),
            switch(
                "Alternating background row colors",
                p.alternating_rows,
                Change::AlternatingRows
            ),
            Surface::new(
                ui.appearance,
                container(
                    column![
                        row![
                            text(concat!("Updates · v", env!("CARGO_PKG_VERSION")))
                                .size(14)
                                .font(iced::Font {
                                    weight: iced::font::Weight::Semibold,
                                    ..ui.appearance.font
                                })
                                .width(Fill),
                            ui.button("Check for updates")
                                .content(
                                    row![
                                        svg(svg::Handle::from_memory(
                                            include_bytes!("icons/update.svg").as_slice()
                                        ))
                                        .width(16)
                                        .height(16)
                                        .style(
                                            move |theme, _| svg::Style {
                                                color: Some(sk_iced::theme::color(
                                                    ui.appearance.tokens(theme).text
                                                )),
                                            }
                                        ),
                                        text("Check for updates").size(13),
                                    ]
                                    .spacing(6)
                                    .align_y(iced::Center)
                                )
                                .enabled(!self.updates.busy && self.updates.prepared.is_none())
                                .on_press(Message::Update(updates::Message::Check(true)))
                                .build(),
                        ]
                        .spacing(6)
                        .align_y(iced::Center),
                        Dropdown::new(
                            ui.appearance,
                            updates::Mode::ALL.to_vec(),
                            Some(p.update_mode),
                            |mode| Message::Settings(Change::UpdateMode(mode))
                        )
                        .width(Fill)
                        .build(),
                        self.updates.release.is_some().then(|| ui
                            .button("Update & restart")
                            .tone(ButtonTone::Important)
                            .enabled(!self.updates.busy)
                            .on_press(Message::Update(updates::Message::Install))
                            .build()),
                        (!self.updates.status.is_empty())
                            .then(|| text(&self.updates.status).size(12)),
                    ]
                    .spacing(6)
                )
                .padding(10)
                .width(Fill)
            )
            .role(SurfaceRole::SettingsCard),
            ui.button("Reset panel layout")
                .width(Fill)
                .on_press(Message::Settings(Change::ResetLayout))
                .build(),
            ui.button("Restore default settings")
                .content(
                    row![
                        svg(svg::Handle::from_memory(
                            include_bytes!("icons/undo.svg").as_slice()
                        ))
                        .width(16)
                        .height(16)
                        .style(move |theme, _| svg::Style {
                            color: Some(sk_iced::theme::color(ui.appearance.tokens(theme).text)),
                        }),
                        text("Restore default settings").size(13),
                    ]
                    .spacing(8)
                    .align_y(iced::Center)
                )
                .width(Fill)
                .on_press(Message::Settings(Change::Restore))
                .build(),
        ]
        .spacing(8);
        let panel = Panel::new(ui.appearance, body).padding(12).width(Fill);
        let button = ui
            .button("Settings")
            .content(
                container(
                    row![
                        image(gear()).width(16).height(16),
                        (p.update_mode == updates::Mode::Check && self.updates.release.is_some())
                            .then(|| text("•").size(16).style(move |theme| {
                                iced::widget::text::Style {
                                    color: Some(sk_iced::theme::color(
                                        ui.appearance.tokens(theme).accent,
                                    )),
                                }
                            })),
                    ]
                    .spacing(2)
                    .align_y(iced::Center),
                )
                .center(Fill),
            )
            .tone(if self.open {
                ButtonTone::Important
            } else {
                ButtonTone::Default
            })
            .width(
                if p.update_mode == updates::Mode::Check && self.updates.release.is_some() {
                    34
                } else {
                    28
                },
            )
            .height(28)
            .padding(0)
            .on_press(Message::Settings(Change::Toggle))
            .build();
        Popup::new(button, panel)
            .max_width(312.)
            .open(self.open)
            .policy(ui.motion)
            .on_dismiss(Message::Settings(Change::Close))
            .into()
    }
}

fn gear() -> iced::widget::image::Handle {
    static ICON: std::sync::OnceLock<iced::widget::image::Handle> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let pixels: Vec<_> = include_bytes!("../assets/settings-alpha.bin")
            .iter()
            .flat_map(|&alpha| [225, 231, 240, alpha])
            .collect();
        iced::widget::image::Handle::from_rgba(20, 20, pixels)
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_with_windows_paths_and_nondefault_choices() {
        let prefs = Preferences {
            update_mode: updates::Mode::Manual,
            always_on_top: false,
            startup_width: 440,
            panel_layout: r#"["horizontal",0.25,"character",["horizontal",0.5,"browser",["vertical",0.5,"view",["horizontal",0.5,"pose","screenshot"]]]]"#.into(),
            confirm_delete: false,
            alternating_rows: false,
            animation_column: "Favorite".into(),
            animation_descending: true,
            pose_column: "Date".into(),
            pose_descending: true,
            table_columns: "-clips.Region,+cutscenes.ID".into(),
            saved_poses_directory: r"D:\Pose sets\Set=1".into(),
            world_placement: true,
            follow: 1,
            capture_pose_thumbnail: false,
            physics: false,
            portrait: false,
            shop_portrait: false,
            lighting: 2,
            lighting_directory: r"C:\Presets\Lighting".into(),
            lighting_file: "Studio.lighting.json".into(),
            upscale: 4,
            max_quality: true,
            show_frame: false,
            remove_background: false,
            screenshot_directory: r"D:\Exports\Screenshots".into(),
            blender_executable: r"E:\Apps\Blender\blender.exe".into(),
            remake_directory: r"E:\Games\Remake".into(),
            revelations_directory: r"E:\Games\Revelations".into(),
        };
        let encoded = prefs.encode().replace('\n', "\r\n");
        assert!(Preferences::decode(&encoded) == prefs);
        assert!(Preferences::decode(&(encoded + "wind=true\r\n")) == prefs);
    }

    #[test]
    fn invalid_settings_keep_safe_defaults_without_discarding_valid_entries() {
        let prefs = Preferences::decode(
            "[rePoser]\nstartup_width=40\nfollow=100\nlighting=100\nupscale=3\nphysics=broken\n",
        );
        assert_eq!(prefs.startup_width, MIN_WIDTH);
        assert_eq!(prefs.follow, workflow::DEFAULT_TRACKING);
        assert_eq!(prefs.lighting, 0);
        assert_eq!(prefs.upscale, 2);
        assert!(prefs.physics);
        assert!(prefs.always_on_top);
    }
}
