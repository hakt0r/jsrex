//! Rendering a vnode tree to an HTML string.

use super::escape::push_escaped;
use super::vnode::{AttrValue, Element, VNode};

/// HTML5 void elements: rendered `<tag/>` with no closing tag, as the JS path
/// (`preact-render-to-string`) does.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "command", "embed", "hr", "img", "input", "keygen", "link",
    "meta", "param", "source", "track", "wbr",
];

/// Render a vnode tree to an HTML string.
pub fn render_to_string(node: &VNode) -> String {
    let mut out = String::new();
    write_node(&mut out, node);
    out
}

fn write_node(out: &mut String, node: &VNode) {
    match node {
        VNode::Text(s) => push_escaped(out, s, false),
        VNode::Raw(s) => out.push_str(s),
        VNode::Element(el) => write_element(out, el),
        VNode::Fragment(children) => {
            for child in children {
                write_node(out, child);
            }
        }
    }
}

fn write_element(out: &mut String, el: &Element) {
    out.push('<');
    out.push_str(&el.tag);
    for (name, value) in &el.attrs {
        // These are modelled structurally, not as attributes.
        if name == "children" || name == "dangerouslySetInnerHTML" {
            continue;
        }
        write_attr(out, name, value);
    }
    if is_void(&el.tag) {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in &el.children {
        write_node(out, child);
    }
    out.push_str("</");
    out.push_str(&el.tag);
    out.push('>');
}

fn write_attr(out: &mut String, name: &str, value: &AttrValue) {
    let name = html_attr_name(name);
    match value {
        AttrValue::Null | AttrValue::Bool(false) => {}
        AttrValue::Bool(true) => {
            out.push(' ');
            out.push_str(name);
        }
        AttrValue::Str(s) => {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            push_escaped(out, s, true);
            out.push('"');
        }
        AttrValue::Int(n) => {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            out.push_str(&n.to_string());
            out.push('"');
        }
        AttrValue::Float(f) => {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            out.push_str(&f.to_string());
            out.push('"');
        }
    }
}

/// Normalise a React/Preact attribute name to its HTML spelling.
fn html_attr_name(name: &str) -> &str {
    match name {
        "className" => "class",
        "htmlFor" => "for",
        other => other,
    }
}

fn is_void(tag: &str) -> bool {
    VOID_ELEMENTS.contains(&tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(node: &VNode) -> String {
        render_to_string(node)
    }

    #[test]
    fn element_with_text_and_attributes() {
        let node = Element::new("a")
            .attr("href", "/x")
            .attr("class", "link")
            .child(VNode::text("go"))
            .into_vnode();
        assert_eq!(r(&node), "<a href=\"/x\" class=\"link\">go</a>");
    }

    #[test]
    fn raw_is_not_escaped() {
        let node = Element::new("div").raw("<b>x</b>").into_vnode();
        assert_eq!(r(&node), "<div><b>x</b></div>");
        assert_eq!(r(&VNode::raw("<hr>")), "<hr>");
    }

    #[test]
    fn void_elements_self_close() {
        assert_eq!(r(&Element::new("br").into_vnode()), "<br/>");
        assert_eq!(
            r(&Element::new("img").attr("src", "a.png").into_vnode()),
            "<img src=\"a.png\"/>"
        );
    }

    #[test]
    fn boolean_and_null_attributes() {
        let on = Element::new("input").attr("disabled", true).into_vnode();
        assert_eq!(r(&on), "<input disabled/>");

        let off = Element::new("input").attr("disabled", false).into_vnode();
        assert_eq!(r(&off), "<input/>");

        let none = Element::new("input").attr("value", ()).into_vnode();
        assert_eq!(r(&none), "<input/>");

        let some = Element::new("input").attr("value", Some(5)).into_vnode();
        assert_eq!(r(&some), "<input value=\"5\"/>");
    }

    #[test]
    fn attribute_names_are_normalised() {
        let node = Element::new("label")
            .attr("className", "lbl")
            .attr("htmlFor", "x")
            .into_vnode();
        assert_eq!(r(&node), "<label class=\"lbl\" for=\"x\"></label>");
    }

    #[test]
    fn fragment_concatenates_children() {
        let node = VNode::fragment([
            Element::new("li").text("1").into_vnode(),
            Element::new("li").text("2").into_vnode(),
        ]);
        assert_eq!(r(&node), "<li>1</li><li>2</li>");

        let inline = VNode::fragment([VNode::text("a"), VNode::text("b")]);
        assert_eq!(r(&inline), "ab");
    }

    #[test]
    fn nested_tree_matches_the_smoke_shape() {
        let node = Element::new("h1").text("hi").into_vnode();
        assert_eq!(r(&node), "<h1>hi</h1>");

        let boxed = Element::new("div")
            .attr("class", "box")
            .child(Element::new("p").child(VNode::text("a<b&c")).into_vnode())
            .into_vnode();
        assert_eq!(r(&boxed), "<div class=\"box\"><p>a&lt;b&amp;c</p></div>");
    }
}
