use iced::{
    Element, Length, Padding, Rectangle, Size, Theme,
    advanced::{Layout, Widget, layout, mouse, renderer, widget::Tree},
    widget::pane_grid::{Axis, Configuration, Node, State},
};
use sk_iced::{components::Appearance, theme::color};

use crate::Message;

mod preview;
pub(super) use preview::{pane_style, snap_preview};

pub(super) const GAP: f32 = super::PAGE_GUTTER as f32;
pub(super) const MIN_PANEL_SIZE: f32 = 120.;
const CONTENT_WIDTH: f32 = 316.;
pub(super) const SCROLLBAR_WIDTH: f32 = 6.;

pub(super) const GRIP_WIDTH: f32 = 28.;

pub(super) fn grip(appearance: Appearance, row_height: f32) -> Element<'static, Message> {
    Element::new(Grip {
        appearance,
        row_height,
    })
}

struct Grip {
    appearance: Appearance,
    row_height: f32,
}

impl Widget<Message, Theme, iced::Renderer> for Grip {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(0.), Length::Fixed(self.row_height))
    }

    fn layout(&mut self, _: &mut Tree, _: &iced::Renderer, _: &layout::Limits) -> layout::Node {
        layout::Node::new(Size::new(0., self.row_height))
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use renderer::Renderer as _;

        // PaneGrid reserves the title widget's bounds. Paint in the header padding,
        // which PaneGrid treats as draggable, so the visible grip is the hit target.
        let origin = layout.position();
        let center_y = origin.y + self.row_height / 2.;
        let foreground = color(self.appearance.tokens(theme).secondary);
        for x in [origin.x - 18., origin.x - 12.] {
            for y in [-7.25, -3.25, 0.75, 4.75] {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x,
                            y: center_y + y,
                            width: 2.5,
                            height: 2.5,
                        },
                        border: iced::Border::default().rounded(1.25),
                        ..Default::default()
                    },
                    foreground,
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Browser,
    View,
    Pose,
    Screenshot,
}

impl Panel {
    const ALL: [Self; 4] = [Self::Browser, Self::View, Self::Pose, Self::Screenshot];

    fn name(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::View => "view",
            Self::Pose => "pose",
            Self::Screenshot => "screenshot",
        }
    }

    fn preferred_height(self) -> f32 {
        match self {
            Self::Browser => 598.,
            Self::View => 444.,
            Self::Pose => 166.,
            Self::Screenshot => 310.,
        }
    }

    fn minimum_height(self) -> f32 {
        match self {
            Self::Browser => 596.,
            _ => self.preferred_height() - 1.,
        }
    }
}

pub(super) fn startup_grid() -> &'static State<Panel> {
    use std::sync::OnceLock;
    static DEFAULT: OnceLock<State<Panel>> = OnceLock::new();
    DEFAULT.get_or_init(default_grid)
}

fn combine(axis: Axis, a: Size, b: Size) -> Size {
    match axis {
        Axis::Horizontal => Size::new(a.width.max(b.width), a.height + GAP + b.height),
        Axis::Vertical => Size::new(a.width + GAP + b.width, a.height.max(b.height)),
    }
}

fn default_grid() -> State<Panel> {
    fn split(
        axis: Axis,
        ratio: f32,
        a: Configuration<Panel>,
        b: Configuration<Panel>,
    ) -> Configuration<Panel> {
        Configuration::Split {
            axis,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    fn above(
        panel: Panel,
        below: Configuration<Panel>,
        below_height: f32,
    ) -> (Configuration<Panel>, f32) {
        let height = panel.preferred_height();
        let total = height + GAP + below_height;
        (
            split(
                Axis::Horizontal,
                (height + GAP / 2.) / total,
                Configuration::Pane(panel),
                below,
            ),
            total,
        )
    }

    use Panel::{Browser, Pose, Screenshot, View};
    let (right, bottom_height) = above(
        Pose,
        Configuration::Pane(Screenshot),
        Screenshot.preferred_height(),
    );
    let bottom = split(Axis::Vertical, 0.5, Configuration::Pane(View), right);
    State::with_configuration(above(Browser, bottom, bottom_height).0)
}

pub(super) fn encode(grid: &State<Panel>) -> String {
    fn encode_node(node: &Node, grid: &State<Panel>) -> serde_json::Value {
        use serde_json::json;
        match node {
            Node::Pane(pane) => json!(grid.get(*pane).unwrap().name()),
            Node::Split {
                axis, ratio, a, b, ..
            } => {
                let axis = match axis {
                    Axis::Horizontal => "horizontal",
                    Axis::Vertical => "vertical",
                };
                json!([axis, ratio, encode_node(a, grid), encode_node(b, grid)])
            }
        }
    }
    encode_node(grid.layout(), grid).to_string()
}

pub(super) fn decode(saved: &str) -> Option<State<Panel>> {
    /// The character controls were a panel of their own before they joined the browser.
    const RETIRED: &str = "character";

    /// The inner value is `None` where only the retired panel was.
    fn decode_node(
        value: &serde_json::Value,
        seen: &mut [bool; Panel::ALL.len()],
        retired: &mut bool,
    ) -> Option<Option<Configuration<Panel>>> {
        if let Some(name) = value.as_str() {
            if name == RETIRED {
                return (!std::mem::replace(retired, true)).then_some(None);
            }
            let index = Panel::ALL.iter().position(|panel| panel.name() == name)?;
            if std::mem::replace(&mut seen[index], true) {
                return None;
            }
            return Some(Some(Configuration::Pane(Panel::ALL[index])));
        }
        let [axis, ratio, first, second] = value.as_array()?.as_slice() else {
            return None;
        };
        let axis = match axis.as_str()? {
            "horizontal" => Axis::Horizontal,
            "vertical" => Axis::Vertical,
            _ => return None,
        };
        let ratio = ratio.as_f64()? as f32;
        if !(ratio > 0. && ratio < 1.) {
            return None;
        }
        let first = decode_node(first, seen, retired)?;
        let second = decode_node(second, seen, retired)?;
        Some(match (first, second) {
            (Some(a), Some(b)) => Some(Configuration::Split {
                axis,
                ratio,
                a: Box::new(a),
                b: Box::new(b),
            }),
            (first, second) => first.or(second),
        })
    }

    let mut seen = [false; Panel::ALL.len()];
    let mut retired = false;
    let configuration = decode_node(&serde_json::from_str(saved).ok()?, &mut seen, &mut retired)?;
    if !seen.into_iter().all(|seen| seen) {
        return None;
    }
    let mut grid = State::with_configuration(configuration?);
    if retired {
        // The browser needs more height now. A wide, short viewport keeps the saved widths.
        fit_dividers(&mut grid, Size::new(1600., 0.));
    }
    Some(grid)
}

pub(super) fn canvas_size(grid: &State<Panel>, viewport: Size, startup: bool) -> Size {
    fn preferred_size(grid: &State<Panel>, node: &Node) -> Size {
        match node {
            Node::Pane(pane) => {
                Size::new(CONTENT_WIDTH, grid.get(*pane).unwrap().preferred_height())
            }
            Node::Split { axis, a, b, .. } => {
                combine(*axis, preferred_size(grid, a), preferred_size(grid, b))
            }
        }
    }

    let preferred = preferred_size(grid, grid.layout());
    Size::new(
        preferred.width.max(viewport.width),
        if startup {
            preferred.height
        } else {
            preferred.height.max(viewport.height)
        },
    )
}

pub(super) fn content_viewport(grid: &State<Panel>, viewport: Size) -> (Size, Padding) {
    let gutter = f32::from(super::PAGE_GUTTER);
    let width = (viewport.width - 2. * gutter).max(0.);
    let height = (viewport.height - 2. * gutter).max(0.);
    let minimum = canvas_size(grid, Size::ZERO, true);
    // Either scrollbar can reduce the space enough to make the other necessary.
    let scrollbar_space = gutter + SCROLLBAR_WIDTH;
    let horizontal = minimum.width > width
        || (minimum.height > height && minimum.width > width - scrollbar_space);
    let vertical =
        minimum.height > height || (horizontal && minimum.height > height - scrollbar_space);

    let right = if vertical { scrollbar_space } else { 0. };
    let bottom = if horizontal { scrollbar_space } else { 0. };
    (
        Size::new((width - right).max(0.), (height - bottom).max(0.)),
        Padding {
            right,
            bottom,
            ..Padding::ZERO
        },
    )
}

/// Keep the controls reachable through the workspace when a pane no longer has its own scroll area.
pub(super) fn fit_dividers(grid: &mut State<Panel>, viewport: Size) {
    fn minimum(grid: &State<Panel>, node: &Node) -> Size {
        match node {
            Node::Pane(pane) => Size::new(CONTENT_WIDTH, grid.get(*pane).unwrap().minimum_height()),
            Node::Split { axis, a, b, .. } => combine(*axis, minimum(grid, a), minimum(grid, b)),
        }
    }

    fn fit(grid: &mut State<Panel>, node: &Node, region: Rectangle) {
        if let Node::Split {
            axis,
            ratio,
            id,
            a,
            b,
        } = node
        {
            let min_a = minimum(grid, a);
            let min_b = minimum(grid, b);
            let (min_a, min_b) = match axis {
                Axis::Horizontal => (min_a.height, min_b.height),
                Axis::Vertical => (min_a.width, min_b.width),
            };
            let (first, second, fitted_ratio) = axis.split(&region, *ratio, GAP, min_a, min_b);
            grid.resize(*id, fitted_ratio);
            fit(grid, a, first);
            fit(grid, b, second);
        }
    }

    let (content, _) = content_viewport(grid, viewport);
    let size = canvas_size(grid, content, false);
    fit(grid, &grid.layout().clone(), Rectangle::with_size(size));
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::pane_grid::{Edge, Region, Target};

    #[test]
    fn workspace_reserves_edge_space_only_for_visible_scrollbars() {
        let grid = startup_grid();
        let minimum = canvas_size(grid, Size::ZERO, true);
        let width = minimum.width + 16.;
        let height = minimum.height + 16.;
        for (viewport, right, bottom) in [
            (Size::new(width, height), 0., 0.),
            (Size::new(width + 30., height - 1.), 14., 0.),
            (Size::new(width - 1., height + 30.), 0., 14.),
            (Size::new(width + 4., height - 1.), 14., 14.),
            (Size::new(width - 1., height + 4.), 14., 14.),
        ] {
            let (content, padding) = content_viewport(grid, viewport);
            assert_eq!(
                padding,
                Padding {
                    right,
                    bottom,
                    ..Padding::ZERO
                }
            );
            assert_eq!(content.width + padding.right + 16., viewport.width);
            assert_eq!(content.height + padding.bottom + 16., viewport.height);
        }
    }

    #[test]
    fn startup_panels_do_not_stretch_with_the_window_height() {
        for width in [316., 692., 856., 1200.] {
            let grid = startup_grid();
            let height = canvas_size(grid, Size::new(width, 520.), true).height;
            let size = canvas_size(grid, Size::new(width, 2160.), true);
            assert_eq!(size.height, height);
            let regions = grid.layout().pane_regions(GAP, MIN_PANEL_SIZE, size);
            for (pane, panel) in grid.iter() {
                let preferred = panel.preferred_height();
                if *panel == Panel::View {
                    assert_eq!(regions[pane].height, 484.);
                } else {
                    assert_eq!(regions[pane].height, preferred);
                }
            }
        }
    }

    #[test]
    fn snapping_keeps_tall_panels_usable_without_local_scrolling() {
        let mut grid = startup_grid().clone();
        let pane = |panel| *grid.iter().find(|(_, value)| **value == panel).unwrap().0;
        let view = pane(Panel::View);
        let browser = pane(Panel::Browser);
        grid.drop(view, Target::Pane(browser, Region::Edge(Edge::Right)));
        let viewport = Size::new(316., 520.);
        fit_dividers(&mut grid, viewport);

        let size = canvas_size(&grid, content_viewport(&grid, viewport).0, false);
        let regions = grid.layout().pane_regions(GAP, MIN_PANEL_SIZE, size);
        for (pane, panel) in grid.iter() {
            assert!(regions[pane].height >= panel.minimum_height());
            assert!(regions[pane].width >= CONTENT_WIDTH);
        }
        assert_eq!(regions[&view].y, regions[&browser].y);
        assert!(size.height > viewport.height);
    }

    #[test]
    fn saved_workspace_round_trips_a_rearranged_and_resized_grid() {
        let mut grid = startup_grid().clone();
        let pane = |panel| *grid.iter().find(|(_, value)| **value == panel).unwrap().0;
        let screenshot = pane(Panel::Screenshot);
        let browser = pane(Panel::Browser);
        grid.drop(screenshot, Target::Pane(browser, Region::Edge(Edge::Right)));
        let split = *grid.layout().splits().next().unwrap();
        grid.resize(split, 0.24);

        let saved = encode(&grid);
        let restored = decode(&saved).unwrap();
        assert_eq!(encode(&restored), saved);
        let size = canvas_size(&grid, Size::new(970., 1100.), false);
        let by_panel = |grid: &State<Panel>| {
            let regions = grid.layout().pane_regions(GAP, MIN_PANEL_SIZE, size);
            Panel::ALL.map(|panel| {
                let id = grid.iter().find(|(_, value)| **value == panel).unwrap().0;
                regions[id]
            })
        };
        assert_eq!(by_panel(&restored), by_panel(&grid));
        assert_ne!(by_panel(&restored), by_panel(startup_grid()));
    }

    #[test]
    fn a_layout_saved_with_the_character_panel_keeps_its_arrangement() {
        let saved = r#"["vertical",0.6,["horizontal",0.2,"character","browser"],["horizontal",0.5,"view",["horizontal",0.4,"pose","screenshot"]]]"#;
        let grid = decode(saved).unwrap();
        assert_eq!(grid.len(), Panel::ALL.len());
        let size = canvas_size(&grid, Size::new(1600., 0.), false);
        let regions = grid.layout().pane_regions(GAP, MIN_PANEL_SIZE, size);
        let region = |panel| regions[grid.iter().find(|(_, value)| **value == panel).unwrap().0];
        for (pane, panel) in grid.iter() {
            assert!(regions[pane].height >= panel.minimum_height());
        }
        assert_eq!(region(Panel::Browser).height, size.height);
        assert!((region(Panel::Browser).width / size.width - 0.6).abs() < 0.01);
        assert!(region(Panel::View).y < region(Panel::Pose).y);
        assert!(!encode(&grid).contains("character"));
        assert!(decode(&saved.replace("\"view\"", "\"character\"")).is_none());
    }

    #[test]
    fn invalid_saved_layout_falls_back_to_the_default() {
        let saved = encode(startup_grid());
        assert!(decode("").is_none());
        assert!(decode(r#"["horizontal",0.5,"character","browser"]"#).is_none());
        assert!(decode(&saved.replace("\"view\"", "\"pose\"")).is_none());
        assert!(decode(&saved.replace("\"vertical\",0.5", "\"vertical\",2")).is_none());
    }
}
