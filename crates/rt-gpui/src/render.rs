//! Turns a [`Scene`] into GPUI elements.
//!
//! The mapping is deliberately mechanical: one scene kind, one builder. Buttons
//! capture their window id so a click can be posted back to the runtime through
//! the event queue.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Div, FontWeight, IntoElement, SharedString};

use crate::app::{push_event, Event};
use crate::scene::{parse_color, Align, Button, Container, Divider, Justify, Label, Scene};

pub fn render_scene(scene: &Scene, window: u32) -> AnyElement {
    match scene {
        Scene::Column(container) => render_container(container, window, true),
        Scene::Row(container) => render_container(container, window, false),
        Scene::Label(label) => render_label(label),
        Scene::Button(button) => render_button(button, window),
        Scene::Spacer => div().flex_grow_1().into_any_element(),
        Scene::Divider(divider) => render_divider(divider),
    }
}

fn render_container(container: &Container, window: u32, column: bool) -> AnyElement {
    let base = if column {
        div().flex().flex_col()
    } else {
        div().flex().flex_row()
    };
    let styled = apply_container(base, container);
    let children = container
        .children
        .iter()
        .map(|child| render_scene(child, window));
    styled.children(children).into_any_element()
}

fn apply_container(element: Div, container: &Container) -> Div {
    let element = apply_layout(element, container);
    let element = apply_decor(element, container);
    apply_alignment(element, container)
}

fn apply_layout(mut element: Div, container: &Container) -> Div {
    if let Some(gap) = container.gap {
        element = element.gap(px(gap));
    }
    if let Some(padding) = container.padding {
        element = element.p(px(padding));
    }
    if let Some(width) = container.width {
        element = element.w(px(width));
    }
    if let Some(height) = container.height {
        element = element.h(px(height));
    }
    if container.grow {
        element = element.flex_grow_1();
    }
    element
}

fn apply_decor(mut element: Div, container: &Container) -> Div {
    if let Some(background) = &container.background {
        element = element.bg(parse_color(background));
    }
    if let Some(border) = &container.border {
        element = element.border_1().border_color(parse_color(border));
    }
    if let Some(radius) = container.radius {
        element = element.rounded(px(radius));
    }
    element
}

fn apply_alignment(mut element: Div, container: &Container) -> Div {
    if let Some(align) = container.align {
        element = apply_align(element, align);
    }
    if let Some(justify) = container.justify {
        element = apply_justify(element, justify);
    }
    element
}

fn apply_align(element: Div, align: Align) -> Div {
    match align {
        Align::Start => element.items_start(),
        Align::Center => element.items_center(),
        Align::End => element.items_end(),
        Align::Stretch => element,
    }
}

fn apply_justify(element: Div, justify: Justify) -> Div {
    match justify {
        Justify::Start => element.justify_start(),
        Justify::Center => element.justify_center(),
        Justify::End => element.justify_end(),
        Justify::Between => element.justify_between(),
    }
}

fn render_label(label: &Label) -> AnyElement {
    let element = div()
        .text_size(px(label.size.unwrap_or(16.0)))
        .font_weight(if label.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        });
    let element = if label.wrap {
        element
    } else {
        element.whitespace_nowrap()
    };
    let element = match &label.color {
        Some(color) => element.text_color(parse_color(color)),
        None => element,
    };
    element.child(label.text.clone()).into_any_element()
}

fn render_button(button: &Button, window: u32) -> AnyElement {
    let id = button.id;
    let frame = apply_button_surface(div().flex().items_center().justify_center(), button);
    let frame = frame
        .p(px(button.padding.unwrap_or(8.0)))
        .rounded(px(button.radius.unwrap_or(4.0)))
        .text_size(px(button.size.unwrap_or(14.0)))
        .font_weight(if button.bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        });
    frame
        .cursor_pointer()
        .id(SharedString::from(format!("gpui-btn-{id}")))
        .active(|style| style.opacity(0.85))
        .on_click(move |_, _, _| push_event(window, Event::Click { id }))
        .child(button.label.clone())
        .into_any_element()
}

fn apply_button_surface(mut element: Div, button: &Button) -> Div {
    if let Some(background) = &button.background {
        element = element.bg(parse_color(background));
    }
    if let Some(color) = &button.color {
        element = element.text_color(parse_color(color));
    }
    element
}

fn render_divider(divider: &Divider) -> AnyElement {
    let color = divider.color.as_deref().unwrap_or("#cccccc");
    div()
        .w_full()
        .h(px(1.0))
        .bg(parse_color(color))
        .into_any_element()
}
