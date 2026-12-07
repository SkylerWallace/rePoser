use iced::{
    Color, Element, Event, Fill, Length, Point, Rectangle, Renderer, Size, Theme,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, renderer, text,
        widget::{Operation, Tree, tree},
    },
    widget::text_input,
};
use sk_iced::components::UiContext;
use std::path::Path;

use crate::Message;

const PATH_FONT: iced::Font = iced::Font::with_name("Cascadia Mono");
const PATH_TEXT_SIZE: iced::Pixels = iced::Pixels(12.0);

pub(super) fn field<'a>(
    ui: UiContext,
    path: &Path,
    edit: impl Fn(String) -> Message + 'a,
    submit: Option<Message>,
) -> Element<'a, Message> {
    let value = path.to_string_lossy().into_owned();
    let input = ui
        .text_input("Folder path", &value)
        .font(PATH_FONT)
        .size(PATH_TEXT_SIZE)
        .width(Fill)
        .on_input(edit)
        .on_submit_maybe(submit)
        .style(move |theme, status| {
            let tokens = ui.appearance.tokens(theme);
            let focused = matches!(status, text_input::Status::Focused { .. });
            let mut style = text_input::default(theme, status);
            style.background = sk_iced::theme::color(tokens.background).into();
            style.border.color = sk_iced::theme::color(if focused {
                tokens.accent
            } else {
                tokens.border
            });
            style.value = if focused {
                sk_iced::theme::color(tokens.text)
            } else {
                Color::TRANSPARENT
            };
            style.placeholder = sk_iced::theme::color(tokens.secondary);
            style.selection = sk_iced::theme::color(tokens.accent);
            style
        })
        .build();
    Element::new(PathInput { input, value, ui })
}

struct PathInput<'a> {
    input: text_input::TextInput<'a, Message>,
    value: String,
    ui: UiContext,
}

impl Widget<Message, Theme, Renderer> for PathInput<'_> {
    fn tag(&self) -> tree::Tag {
        self.input.tag()
    }
    fn state(&self) -> tree::State {
        self.input.state()
    }
    fn size(&self) -> Size<Length> {
        Widget::size(&self.input)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        Widget::layout(&mut self.input, tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use text::{Paragraph, Renderer as _};
        type ParagraphType = <Renderer as text::Renderer>::Paragraph;
        Widget::draw(
            &self.input,
            tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );

        if self.value.is_empty()
            || tree
                .state
                .downcast_ref::<text_input::State<ParagraphType>>()
                .is_focused()
        {
            return;
        }
        let Some(text_layout) = layout.children().next() else {
            return;
        };
        let bounds = text_layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let path_text = text::Text {
            content: self.value.as_str(),
            bounds: Size::new(f32::INFINITY, bounds.height),
            size: PATH_TEXT_SIZE,
            line_height: text::LineHeight::default(),
            font: PATH_FONT,
            align_x: text::Alignment::Default,
            align_y: iced::alignment::Vertical::Center,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::default(),
        };
        let width = ParagraphType::with_text(path_text).min_width();
        let overflow = (width - bounds.width).max(0.);
        // The renderer keeps paragraph references weak until paint. Queue owned text here.
        renderer.fill_text(
            path_text.with_content(self.value.clone()),
            Point::new(bounds.x - overflow, bounds.center_y()),
            sk_iced::theme::color(self.ui.appearance.tokens(theme).text),
            clip,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.input.update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.input.operate(tree, layout, renderer, operation);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.input
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
}
