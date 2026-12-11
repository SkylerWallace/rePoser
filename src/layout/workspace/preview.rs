use std::collections::BTreeMap;

use iced::{
    Element, Event, Fill, Length, Point, Rectangle, Size, Theme,
    advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, renderer, widget::Tree},
    widget::pane_grid::{self, Pane},
};

use crate::Message;

pub(in crate::layout) fn pane_style(theme: &Theme) -> pane_grid::Style {
    let mut style = pane_grid::default(theme);
    // Keep the grid's built-in hit testing and divider styling. The stack draws the
    // highlight in a later layer so clipped tabs and lists can't paint over it.
    style.hovered_region.background = iced::Color::TRANSPARENT.into();
    style.hovered_region.border = iced::Border::default();
    style
}

pub(in crate::layout) fn snap_preview(
    picked: Option<Pane>,
    regions: BTreeMap<Pane, Rectangle>,
) -> Element<'static, Message> {
    Element::new(Preview { picked, regions })
}

struct Preview {
    picked: Option<Pane>,
    regions: BTreeMap<Pane, Rectangle>,
}

#[derive(Default)]
struct Press(Option<Point>);

impl Widget<Message, Theme, iced::Renderer> for Preview {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        iced::advanced::widget::tree::Tag::of::<Press>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(Press::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.resolve(Fill, Fill, Size::ZERO))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        _: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        use iced::touch;

        let press = &mut tree.state.downcast_mut::<Press>().0;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                *press = cursor.position_over(layout.bounds());
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. })
            | Event::Window(iced::window::Event::Unfocused) => *press = None,
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use renderer::Renderer as _;

        let canvas = layout.bounds();
        let (Some(picked), Some(origin), Some(pointer), Some(clip)) = (
            self.picked,
            tree.state.downcast_ref::<Press>().0,
            cursor.position_over(canvas),
            canvas.intersection(viewport),
        ) else {
            return;
        };
        // Match PaneGrid's drag deadband and use its canvas-relative geometry.
        if origin.distance(pointer) <= 10. {
            return;
        }
        let offset = iced::Vector::new(canvas.x, canvas.y);
        let pointer = pointer - offset;
        let Some(bounds) = target_bounds(
            canvas.size(),
            pointer,
            self.regions
                .iter()
                .filter(|(pane, _)| **pane != picked)
                .map(|(_, bounds)| *bounds),
        ) else {
            return;
        };
        let highlight = pane_grid::default(theme).hovered_region;
        renderer.with_layer(clip, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: bounds + offset,
                    border: highlight.border,
                    ..Default::default()
                },
                highlight.background,
            );
        });
    }
}

fn target_bounds(
    canvas: Size,
    pointer: Point,
    panes: impl Iterator<Item = Rectangle>,
) -> Option<Rectangle> {
    // The native grid prioritizes the workspace edge strips before the pane under the pointer.
    let frame = Rectangle::with_size(canvas);
    let edge = canvas.width.min(canvas.height) / 25.;
    if pointer.x > 0. && pointer.x < edge {
        return Some(Rectangle {
            width: edge,
            ..frame
        });
    }
    if pointer.x > frame.width - edge && pointer.x < frame.width {
        return Some(Rectangle {
            x: frame.width - edge,
            width: edge,
            ..frame
        });
    }
    if pointer.y > 0. && pointer.y < edge {
        return Some(Rectangle {
            height: edge,
            ..frame
        });
    }
    if pointer.y > frame.height - edge && pointer.y < frame.height {
        return Some(Rectangle {
            y: frame.height - edge,
            height: edge,
            ..frame
        });
    }

    let mut panes = panes;
    let bounds = panes.find(|bounds| bounds.contains(pointer))?;
    let (x, y) = (pointer.x - bounds.x, pointer.y - bounds.y);
    Some(if x < bounds.width / 3. {
        Rectangle {
            width: bounds.width / 2.,
            ..bounds
        }
    } else if x > 2. * bounds.width / 3. {
        Rectangle {
            x: bounds.center_x(),
            width: bounds.width / 2.,
            ..bounds
        }
    } else if y < bounds.height / 3. {
        Rectangle {
            height: bounds.height / 2.,
            ..bounds
        }
    } else if y > 2. * bounds.height / 3. {
        Rectangle {
            y: bounds.center_y(),
            height: bounds.height / 2.,
            ..bounds
        }
    } else {
        bounds
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::renderer::{Headless, Renderer as _};
    use iced::widget::{Space, container, stack};

    #[test]
    fn preview_is_painted_over_clipped_panel_content() {
        let (mut grid, source) = pane_grid::State::new(());
        let (target, _) = grid.split(pane_grid::Axis::Vertical, source, ()).unwrap();
        let size = Size::new(320., 220.);
        let regions = grid.layout().pane_regions(8., 100., size);
        let pointer = regions[&target].center();
        let bounds = Rectangle::with_size(size);
        let red = container(Space::new().width(Fill).height(Fill)).style(|_| container::Style {
            background: Some(iced::Color::from_rgb8(255, 0, 0).into()),
            ..Default::default()
        });
        let clipped_content = stack![Space::new().width(Fill).height(Fill), red];
        let mut element: Element<'_, Message> =
            stack![clipped_content, snap_preview(Some(source), regions)].into();
        let mut renderer = iced::Renderer::new(iced::Font::DEFAULT, 13.0.into());
        let mut tree = Tree::new(&element);
        let node =
            element
                .as_widget_mut()
                .layout(&mut tree, &renderer, &layout::Limits::new(size, size));
        let layout = Layout::new(&node);
        element.as_widget_mut().update(
            &mut tree,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            layout,
            mouse::Cursor::Available(Point::new(20., 16.)),
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut Shell::new(&mut Vec::new()),
            &bounds,
        );
        renderer.reset(bounds);
        element.as_widget().draw(
            &tree,
            &mut renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: iced::Color::WHITE,
            },
            layout,
            mouse::Cursor::Available(pointer),
            &bounds,
        );
        let pixels = renderer.screenshot(Size::new(320, 220), 1., iced::Color::BLACK);
        let pixel = |x: usize, y: usize| &pixels[(y * 320 + x) * 4..][..4];
        assert_eq!(pixel(80, 110), &[255, 0, 0, 255]);
        let tinted = pixel(240, 110);
        assert!(tinted[0] < 255 && tinted[2] > 0, "{tinted:?}");
    }
}
