//! The columns each clip list shows, and the header menu that changes them.
use super::*;
use iced::{Point, widget::row};

/// Room for the text column, table padding, and the list rail.
const GAMEPLAY_RESERVE: f32 = 110.;
const DIVIDER_WIDTH: f32 = 6.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum TableColumn {
    Clip(SceneColumn),
    Gameplay(GameplayColumn),
    Cutscene(SceneColumn),
}

impl TableColumn {
    fn all() -> impl Iterator<Item = Self> {
        SceneColumn::ALL
            .into_iter()
            .map(Self::Clip)
            .chain(GameplayColumn::ALL.into_iter().map(Self::Gameplay))
            .chain(SceneColumn::CUTSCENE.into_iter().map(Self::Cutscene))
    }

    /// Every column of the same list, in display order.
    fn siblings(self) -> impl Iterator<Item = Self> {
        Self::all()
            .filter(move |column| std::mem::discriminant(column) == std::mem::discriminant(&self))
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cutscene(SceneColumn::Description) => "Cutscene",
            Self::Cutscene(SceneColumn::Name) => "ID",
            Self::Clip(column) | Self::Cutscene(column) => column.label(),
            Self::Gameplay(column) => column.label(),
        }
    }

    /// Without this column, a row could not be told apart from the others.
    fn required(self) -> bool {
        matches!(
            self,
            Self::Clip(SceneColumn::Name)
                | Self::Gameplay(GameplayColumn::Name)
                | Self::Cutscene(SceneColumn::Description)
        )
    }

    /// Whether the list has room for this column until the user chooses.
    fn fits(self, panel_width: f32) -> bool {
        match self {
            Self::Cutscene(SceneColumn::Region) => panel_width >= 860.,
            Self::Cutscene(SceneColumn::Name) => panel_width >= 560.,
            Self::Clip(SceneColumn::Length) | Self::Gameplay(GameplayColumn::Length) => {
                panel_width >= 400.
            }
            _ => true,
        }
    }

    /// Where the column keeps its adjustable width.
    fn slot(self) -> Option<usize> {
        match self {
            Self::Clip(SceneColumn::Chapter) | Self::Gameplay(GameplayColumn::Name) => Some(0),
            Self::Clip(SceneColumn::Name) | Self::Gameplay(GameplayColumn::Group) => Some(1),
            Self::Clip(SceneColumn::Region) | Self::Gameplay(GameplayColumn::Length) => Some(2),
            Self::Clip(SceneColumn::Length) | Self::Gameplay(GameplayColumn::Favorite) => Some(3),
            Self::Clip(SceneColumn::Favorite) => Some(4),
            _ => None,
        }
    }

    fn key(self) -> String {
        let list = match self {
            Self::Clip(_) => "clips",
            Self::Gameplay(_) => "gameplay",
            Self::Cutscene(_) => "cutscenes",
        };
        format!("{list}.{}", self.label())
    }

    fn sort(self) -> LayoutMessage {
        match self {
            Self::Clip(column) | Self::Cutscene(column) => LayoutMessage::Sort(column),
            Self::Gameplay(column) => LayoutMessage::SortGameplay(column),
        }
    }
}

/// Columns the user turned on or off. The others follow the panel's width.
#[derive(Default)]
pub(super) struct ColumnChoices(BTreeMap<TableColumn, bool>);

impl ColumnChoices {
    pub fn shown(&self, column: TableColumn, panel_width: f32) -> bool {
        column.required()
            || self
                .0
                .get(&column)
                .copied()
                .unwrap_or_else(|| column.fits(panel_width))
    }

    pub fn visible(&self, list: TableColumn, panel_width: f32) -> Vec<TableColumn> {
        list.siblings()
            .filter(|&column| self.shown(column, panel_width))
            .collect()
    }

    pub fn toggle(&mut self, column: TableColumn, panel_width: f32) {
        let show = !self.shown(column, panel_width);
        if show == column.fits(panel_width) {
            self.0.remove(&column);
        } else {
            self.0.insert(column, show);
        }
    }

    pub fn encode(&self) -> String {
        self.0
            .iter()
            .map(|(column, &shown)| format!("{}{}", if shown { '+' } else { '-' }, column.key()))
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn decode(value: &str) -> Self {
        Self(
            value
                .split(',')
                .filter_map(|entry| {
                    let (shown, key) = match entry.split_at_checked(1)? {
                        ("+", key) => (true, key),
                        ("-", key) => (false, key),
                        _ => return None,
                    };
                    let column = TableColumn::all().find(|column| column.key() == key)?;
                    Some((column, shown))
                })
                .collect(),
        )
    }
}

/// A list's visible columns with adjustable widths. One of them has no width
/// of its own and fills the space the others leave.
pub(super) struct FittedColumns<const N: usize> {
    pub columns: Vec<(TableColumn, Option<usize>)>,
    pub widths: [f32; N],
    minimums: [f32; N],
    budget: f32,
}

impl<const N: usize> FittedColumns<N> {
    fn new(
        visible: Vec<TableColumn>,
        preferred: [f32; N],
        minimums: [f32; N],
        budget: impl Fn(f32) -> f32,
    ) -> Self {
        let fill = visible
            .iter()
            .position(|column| column.slot().is_none())
            .or_else(|| visible.iter().position(|column| column.required()));
        let columns: Vec<_> = visible
            .into_iter()
            .enumerate()
            .map(|(index, column)| (column, column.slot().filter(|_| Some(index) != fill)))
            .collect();
        let used = |widths: [f32; N]| {
            std::array::from_fn::<_, N, _>(|slot| {
                if columns.iter().any(|&(_, used)| used == Some(slot)) {
                    widths[slot]
                } else {
                    0.
                }
            })
        };
        let minimums = used(minimums);
        let total: f32 = minimums.iter().sum();
        let budget = budget(total).max(0.);
        let scale = (budget / total).min(1.);
        let minimums = minimums.map(|minimum| minimum * scale);
        Self {
            widths: fitted_widths(used(preferred), minimums, budget),
            columns,
            minimums,
            budget,
        }
    }

    fn width(&self, slot: Option<usize>) -> Length {
        slot.map_or(Fill, |slot| Length::Fixed(self.widths[slot]))
    }

    /// One row's text under the header at `index`.
    pub fn cell<'a>(
        &self,
        index: usize,
        value: impl iced::widget::text::IntoFragment<'a>,
    ) -> Element<'a, Message> {
        // Columns after the flexible one have their divider in front of the label.
        let leading = self.columns[..index].iter().any(|(_, slot)| slot.is_none());
        container(list_text(value))
            .width(self.width(self.columns[index].1))
            .padding(iced::Padding {
                left: if leading { 4. + DIVIDER_WIDTH } else { 4. },
                right: 4.,
                ..Default::default()
            })
            .clip(true)
            .into()
    }

    /// The new preferred widths. Hidden columns keep theirs.
    fn resized(&self, mut preferred: [f32; N], column: TableColumn, width: f32) -> [f32; N] {
        for slot in self.columns.iter().filter_map(|&(_, slot)| slot) {
            preferred[slot] = self.widths[slot];
        }
        if let Some(slot) = column.slot() {
            preferred[slot] = width;
        }
        preferred
    }

    pub fn header(
        &self,
        ui: UiContext,
        sorted: TableColumn,
        descending: bool,
        panel_width: f32,
    ) -> Element<'static, Message> {
        let total: f32 = self.widths.iter().sum();
        let mut leading = false;
        let cells = self
            .columns
            .iter()
            .map(|&(column, slot)| {
                leading |= slot.is_none();
                HeaderCell {
                    column,
                    width: self.width(slot),
                    divider: slot.map(|slot| Divider {
                        leading,
                        width: self.widths[slot],
                        minimum: self.minimums[slot],
                        maximum: (self.budget - total + self.widths[slot]).max(self.minimums[slot]),
                    }),
                }
            })
            .collect();
        table_header(ui, cells, sorted, descending, panel_width)
    }
}

pub(super) struct HeaderCell {
    pub column: TableColumn,
    pub width: Length,
    pub divider: Option<Divider>,
}

#[derive(Clone, Copy)]
pub(super) struct Divider {
    leading: bool,
    width: f32,
    minimum: f32,
    maximum: f32,
}

/// Click to sort, drag a divider to resize, and right-click to choose columns.
pub(super) fn table_header(
    ui: UiContext,
    cells: Vec<HeaderCell>,
    sorted: TableColumn,
    descending: bool,
    panel_width: f32,
) -> Element<'static, Message> {
    let columns: Vec<_> = cells.iter().map(|cell| cell.column).collect();
    let resize: Vec<_> = cells
        .iter()
        .map(|cell| match cell.divider {
            Some(Divider { leading: true, .. }) => HeaderResize::Leading(DIVIDER_WIDTH),
            Some(_) => HeaderResize::Trailing(DIVIDER_WIDTH),
            None => HeaderResize::None,
        })
        .collect();
    let header = Row::with_children(cells.into_iter().map(|cell| {
        let column = cell.column;
        let indicator = match (column == sorted, descending) {
            (true, true) => " ▾",
            (true, false) => " ▴",
            _ => "",
        };
        let label = container(list_text(format!("{}{indicator}", column.label())))
            .width(Fill)
            .padding([2, 4])
            .clip(true);
        let Some(limits) = cell.divider else {
            return label.width(cell.width).into();
        };
        let divider = ColumnResize::new(ui.appearance, limits.width)
            .leading(limits.leading)
            .limits(limits.minimum, limits.maximum)
            .on_resize(move |width| {
                Message::Layout(LayoutMessage::ResizeColumn(column, width, panel_width))
            })
            .build();
        let content = if limits.leading {
            row![divider, label]
        } else {
            row![label, divider]
        };
        content.width(cell.width).align_y(iced::Center).into()
    }))
    .width(Fill)
    .height(26)
    .align_y(iced::Center)
    .spacing(4)
    .padding(iced::Padding {
        left: 6.,
        right: 22.,
        ..Default::default()
    });
    let list = sorted;
    TableHeader::new(ui.appearance, header)
        .columns(resize)
        .on_sort(move |index| Message::Layout(columns[index].sort()))
        .on_context(move |point| {
            Message::Layout(LayoutMessage::ColumnMenu(list, point, panel_width))
        })
        .build()
}

pub(super) struct ColumnMenu {
    list: TableColumn,
    point: Point,
    panel_width: f32,
    pub open: bool,
}

impl Layout {
    pub(super) fn open_column_menu(&mut self, list: TableColumn, point: Point, panel_width: f32) {
        // The header reports its position inside the scrolled workspace.
        self.column_menu = Some(ColumnMenu {
            list,
            point: point - self.workspace_scroll,
            panel_width,
            open: true,
        });
    }

    /// Always wraps the page, so opening the menu never resets a list's scroll position.
    pub(super) fn column_menu<'a>(
        &'a self,
        ui: UiContext,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        use sk_iced::components::{Menu, Popup};

        let menu = self.column_menu.as_ref();
        let mut choices = Column::new().push(text("Columns").size(13)).spacing(8);
        if let Some(menu) = menu {
            for column in menu.list.siblings() {
                let width = menu.panel_width;
                choices = choices.push(
                    ui.checkbox(self.columns.shown(column, width))
                        .label(column.label())
                        .size(15)
                        .text_size(13)
                        .enabled(!column.required())
                        .on_toggle(move |_| {
                            Message::Layout(LayoutMessage::ToggleColumn(column, width))
                        })
                        .build(),
                );
            }
        }
        Popup::new(
            base,
            Menu::new(ui.appearance, ui.motion)
                .content(choices)
                .clip(false)
                .padding(12)
                .width(180),
        )
        .open(menu.is_some_and(|menu| menu.open))
        .at(menu.map_or(Point::ORIGIN, |menu| menu.point))
        .max_width(180.)
        .capture_outside(true)
        .dismiss_any_button(true)
        .on_dismiss(Message::Layout(LayoutMessage::CloseColumnMenu))
        .into()
    }

    pub(super) fn clip_columns(&self, panel_width: f32) -> FittedColumns<5> {
        FittedColumns::new(
            self.columns
                .visible(TableColumn::Clip(SceneColumn::Name), panel_width),
            self.column_widths,
            COLUMN_MINIMUMS,
            |minimum| panel_width - (panel_width - minimum).clamp(92., 184.),
        )
    }

    pub(super) fn gameplay_columns(&self, panel_width: f32) -> FittedColumns<4> {
        FittedColumns::new(
            self.columns
                .visible(TableColumn::Gameplay(GameplayColumn::Name), panel_width),
            self.gameplay_widths,
            GAMEPLAY_MINIMUMS,
            |_| panel_width - GAMEPLAY_RESERVE,
        )
    }

    pub(super) fn resize_column(&mut self, column: TableColumn, width: f32, panel_width: f32) {
        match column {
            TableColumn::Clip(_) => {
                self.column_widths =
                    self.clip_columns(panel_width)
                        .resized(self.column_widths, column, width);
            }
            TableColumn::Gameplay(_) => {
                self.gameplay_widths =
                    self.gameplay_columns(panel_width)
                        .resized(self.gameplay_widths, column, width);
            }
            TableColumn::Cutscene(_) => {}
        }
    }
}

fn fitted_widths<const N: usize>(preferred: [f32; N], minimums: [f32; N], budget: f32) -> [f32; N] {
    let preferred = std::array::from_fn::<_, N, _>(|index| preferred[index].max(minimums[index]));
    let extra: f32 = preferred.iter().zip(minimums).map(|(w, min)| w - min).sum();
    let available = (budget - minimums.iter().sum::<f32>()).max(0.);
    let scale = if extra > available {
        available / extra
    } else {
        1.
    };
    std::array::from_fn(|index| minimums[index] + (preferred[index] - minimums[index]) * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 1180.;

    #[test]
    fn widths_keep_space_for_the_text_column() {
        let mut layout = Layout::new();
        for width in [300., 420., 580., WIDE] {
            let clips: f32 = layout.clip_columns(width).widths.iter().sum();
            assert!(clips <= width - 91.9, "{width}: {clips}");
            let gameplay: f32 = layout.gameplay_columns(width).widths.iter().sum();
            assert!(gameplay <= width - 109.9, "{width}: {gameplay}");
        }
        layout.column_widths = [76., 158., 174., 70., 120.];
        assert_eq!(layout.clip_columns(WIDE).widths, layout.column_widths);
        layout.column_widths = [100., 300., 270., 90., 160.];
        assert!(
            layout
                .clip_columns(580.)
                .widths
                .iter()
                .zip(COLUMN_MINIMUMS)
                .all(|(width, minimum)| *width >= minimum)
        );
    }

    #[test]
    fn hidden_columns_leave_their_space_and_come_back_the_same() {
        let mut layout = Layout::new();
        let before = layout.column_widths;
        let region = TableColumn::Clip(SceneColumn::Region);
        let hide = |layout: &mut Layout, column| {
            layout
                .update(LayoutMessage::ToggleColumn(column, WIDE))
                .unwrap();
        };
        hide(&mut layout, region);
        let columns = layout.clip_columns(WIDE);
        assert!(columns.columns.iter().all(|&(column, _)| column != region));
        assert_eq!(columns.widths[2], 0.);

        // Resizing another column must not forget the hidden one's width.
        let name = TableColumn::Clip(SceneColumn::Name);
        layout
            .update(LayoutMessage::ResizeColumn(name, 210., WIDE))
            .unwrap();
        assert_eq!(layout.column_widths[1..3], [210., before[2]]);
        hide(&mut layout, region);
        assert_eq!(layout.clip_columns(WIDE).widths[2], before[2]);
        assert_eq!(layout.columns.encode(), "");

        // Without Description, the name fills the row.
        hide(&mut layout, TableColumn::Clip(SceneColumn::Description));
        let columns = layout.clip_columns(WIDE);
        assert!(columns.columns.contains(&(name, None)));
        assert_eq!(
            columns
                .columns
                .iter()
                .filter(|(_, slot)| slot.is_none())
                .count(),
            1
        );
    }

    #[test]
    fn a_list_always_keeps_the_column_that_names_its_rows() {
        let mut choices = ColumnChoices::default();
        for column in TableColumn::all() {
            choices.0.insert(column, false);
        }
        for list in [
            TableColumn::Clip(SceneColumn::Name),
            TableColumn::Gameplay(GameplayColumn::Name),
            TableColumn::Cutscene(SceneColumn::Description),
        ] {
            assert_eq!(choices.visible(list, WIDE), [list]);
        }
    }

    #[test]
    fn choices_survive_a_restart_and_override_the_automatic_columns() {
        let mut choices = ColumnChoices::default();
        let id = TableColumn::Cutscene(SceneColumn::Name);
        let length = TableColumn::Gameplay(GameplayColumn::Length);
        assert!(!choices.shown(id, 400.) && choices.shown(id, 600.));
        choices.toggle(id, 400.);
        choices.toggle(length, 600.);
        let saved = choices.encode();
        assert_eq!(saved, "-gameplay.Length,+cutscenes.ID");
        let restored = ColumnChoices::decode(&format!("{saved},-clips.Nope,oops,,é"));
        assert!(restored.0 == choices.0);
        assert!(restored.shown(id, 400.) && !restored.shown(length, 600.));
    }

    #[test]
    fn the_menu_opens_at_the_pointer_in_a_scrolled_workspace() {
        let mut layout = Layout::new();
        layout
            .update(LayoutMessage::Scrolled(iced::Vector::new(0., 300.)))
            .unwrap();
        layout
            .update(LayoutMessage::ColumnMenu(
                TableColumn::Clip(SceneColumn::Name),
                Point::new(40., 420.),
                WIDE,
            ))
            .unwrap();
        let menu = layout.column_menu.as_ref().unwrap();
        assert!(menu.open && menu.point == Point::new(40., 120.));
        layout.update(LayoutMessage::CloseColumnMenu).unwrap();
        assert!(!layout.column_menu.as_ref().unwrap().open);
    }
}
