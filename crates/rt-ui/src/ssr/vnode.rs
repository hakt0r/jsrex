//! The server-renderable vnode model: attributes, elements and nodes.

/// An attribute value.
///
/// `Null` and `Bool(false)` render nothing; `Bool(true)` renders a bare
/// attribute (`disabled`), matching both HTML and `preact-render-to-string`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum AttrValue {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f64),
    Null,
}

impl From<&str> for AttrValue {
    fn from(value: &str) -> Self {
        AttrValue::Str(value.to_owned())
    }
}
impl From<String> for AttrValue {
    fn from(value: String) -> Self {
        AttrValue::Str(value)
    }
}
impl From<bool> for AttrValue {
    fn from(value: bool) -> Self {
        AttrValue::Bool(value)
    }
}
impl From<i64> for AttrValue {
    fn from(value: i64) -> Self {
        AttrValue::Int(value)
    }
}
impl From<i32> for AttrValue {
    fn from(value: i32) -> Self {
        AttrValue::Int(i64::from(value))
    }
}
impl From<u32> for AttrValue {
    fn from(value: u32) -> Self {
        AttrValue::Int(i64::from(value))
    }
}
impl From<f64> for AttrValue {
    fn from(value: f64) -> Self {
        AttrValue::Float(value)
    }
}
impl From<()> for AttrValue {
    fn from((): ()) -> Self {
        AttrValue::Null
    }
}
impl<T: Into<AttrValue>> From<Option<T>> for AttrValue {
    fn from(value: Option<T>) -> Self {
        match value {
            Some(v) => v.into(),
            None => AttrValue::Null,
        }
    }
}

/// An element: a tag, attributes and children.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, AttrValue)>,
    pub children: Vec<VNode>,
}

impl Element {
    /// An element with no attributes or children.
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            attrs: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Add an attribute. `className`/`htmlFor` are normalised to `class`/`for`.
    pub fn attr(mut self, name: impl Into<String>, value: impl Into<AttrValue>) -> Self {
        self.attrs.push((name.into(), value.into()));
        self
    }

    /// Append one child.
    pub fn child(mut self, node: impl Into<VNode>) -> Self {
        self.children.push(node.into());
        self
    }

    /// Append many children.
    pub fn children(mut self, nodes: impl IntoIterator<Item = VNode>) -> Self {
        self.children.extend(nodes);
        self
    }

    /// Append an escaped text child.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.children.push(VNode::Text(text.into()));
        self
    }

    /// Append a verbatim (unescaped) HTML child — Preact's
    /// `dangerouslySetInnerHTML`.
    pub fn raw(mut self, html: impl Into<String>) -> Self {
        self.children.push(VNode::Raw(html.into()));
        self
    }

    /// Wrap into a [`VNode`].
    pub fn into_vnode(self) -> VNode {
        VNode::Element(self)
    }
}

/// A node in a server-renderable tree.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum VNode {
    /// Text; escaped on render.
    Text(String),
    /// Verbatim HTML; **not** escaped (Preact's `dangerouslySetInnerHTML`).
    Raw(String),
    /// An element.
    Element(Element),
    /// Children with no wrapper element. Rendered by concatenation (the JS path
    /// uses preact-render-to-string's literal `<>`/`</>`; we emit the children
    /// alone, which is valid HTML).
    Fragment(Vec<VNode>),
}

impl VNode {
    /// An escaped text node.
    pub fn text(text: impl Into<String>) -> Self {
        VNode::Text(text.into())
    }

    /// A verbatim (unescaped) HTML node.
    pub fn raw(html: impl Into<String>) -> Self {
        VNode::Raw(html.into())
    }

    /// A fragment of children.
    pub fn fragment(children: impl IntoIterator<Item = VNode>) -> Self {
        VNode::Fragment(children.into_iter().collect())
    }
}

impl From<&str> for VNode {
    fn from(value: &str) -> Self {
        VNode::Text(value.to_owned())
    }
}
impl From<String> for VNode {
    fn from(value: String) -> Self {
        VNode::Text(value)
    }
}
impl From<Element> for VNode {
    fn from(value: Element) -> Self {
        VNode::Element(value)
    }
}
