use std::cell::RefCell;
use std::io;
use std::marker::PhantomData;

use html5ever::tendril::StrTendril;
use html5ever::tree_builder::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::{local_name, ns, Attribute, LocalName, Namespace, QualName};
use serde_json::{json, Value as JsonValue};

use super::{failed, MAX_DEPTH, MAX_NODES};

pub(super) struct ParsedNode {
    kind: NodeKind,
    parent: Option<usize>,
    children: Vec<usize>,
    template_contents: Option<usize>,
}

pub(super) enum NodeKind {
    Document,
    Fragment,
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
    },
    Text(String),
    Comment(String),
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },
}

impl ParsedNode {
    fn new(kind: NodeKind) -> Self {
        Self {
            kind,
            parent: None,
            children: Vec::new(),
            template_contents: None,
        }
    }
}

pub(super) struct ParsedTree {
    nodes: Vec<ParsedNode>,
    document: usize,
}

impl ParsedTree {
    pub(super) fn into_events(self) -> Result<JsonValue, io::Error> {
        if self.nodes.len() > MAX_NODES {
            return Err(failed(&format!(
                "HTML tree has {} nodes; the parser limit is {MAX_NODES}",
                self.nodes.len()
            )));
        }
        let mut events = Vec::new();
        let mut stack = vec![Task::Enter(self.document)];
        let mut depth = 0usize;
        while let Some(task) = stack.pop() {
            match task {
                Task::ExitElement => {
                    depth -= 1;
                    events.push(json!({ "t": "close" }));
                }
                Task::Enter(index) => {
                    let node = &self.nodes[index];
                    match &node.kind {
                        NodeKind::Document | NodeKind::Fragment => {
                            let children = root_children(node, &self.nodes);
                            push_children(&mut stack, children);
                        }
                        NodeKind::Element { name, attrs } => {
                            depth += 1;
                            if depth > MAX_DEPTH {
                                return Err(failed(&format!(
                                    "HTML tree is deeper than the {MAX_DEPTH}-level limit"
                                )));
                            }
                            events.push(open_event(name, attrs));
                            stack.push(Task::ExitElement);
                            let children = children_of(node, &self.nodes);
                            push_children(&mut stack, children);
                        }
                        NodeKind::Text(data) => events.push(json!({ "t": "text", "data": data })),
                        NodeKind::Comment(data) => {
                            events.push(json!({ "t": "comment", "data": data }))
                        }
                        NodeKind::Doctype {
                            name,
                            public_id,
                            system_id,
                        } => events.push(json!({
                            "t": "doctype",
                            "name": name,
                            "publicId": public_id,
                            "systemId": system_id,
                        })),
                    }
                }
            }
        }
        Ok(json!({
            "kind": if matches!(&self.nodes[self.document].kind, NodeKind::Document) {
                "document"
            } else {
                "fragment"
            },
            "events": events,
        }))
    }
}

enum Task {
    Enter(usize),
    ExitElement,
}

fn push_children(stack: &mut Vec<Task>, children: &[usize]) {
    for &child in children.iter().rev() {
        stack.push(Task::Enter(child));
    }
}

fn children_of<'a>(node: &'a ParsedNode, nodes: &'a [ParsedNode]) -> &'a [usize] {
    match node.template_contents {
        Some(contents) => &nodes[contents].children,
        None => &node.children,
    }
}

// html5ever's fragment parser builds a synthetic `<html>` root around the
// fragment; the DOM fragment is that element's children.
fn root_children<'a>(node: &'a ParsedNode, nodes: &'a [ParsedNode]) -> &'a [usize] {
    if !matches!(node.kind, NodeKind::Fragment) {
        return &node.children;
    }
    node.children
        .iter()
        .find_map(|&index| match &nodes[index].kind {
            NodeKind::Element { name, .. }
                if name.ns == ns!(html) && name.local == local_name!("html") =>
            {
                Some(&nodes[index].children)
            }
            _ => None,
        })
        .unwrap_or(&node.children)
}

fn open_event(name: &QualName, attrs: &[Attribute]) -> JsonValue {
    let attributes: Vec<JsonValue> = attrs
        .iter()
        .map(|attr| json!([attribute_name(attr), attr.value.as_ref()]))
        .collect();
    json!({
        "t": "open",
        "name": qualified_name(name),
        "ns": name.ns.to_string(),
        "attrs": attributes,
    })
}

fn qualified_name(name: &QualName) -> String {
    match &name.prefix {
        Some(prefix) => format!("{}:{}", prefix, name.local),
        None => name.local.to_string(),
    }
}

fn attribute_name(attr: &Attribute) -> String {
    qualified_name(&attr.name)
}

pub(super) struct Sink {
    nodes: RefCell<Vec<ParsedNode>>,
}

impl Sink {
    pub(super) fn new(root: NodeKind) -> Self {
        Self {
            nodes: RefCell::new(vec![ParsedNode::new(root)]),
        }
    }

    fn add(&self, kind: NodeKind) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(ParsedNode::new(kind));
        nodes.len() - 1
    }
}

fn append_text(nodes: &mut Vec<ParsedNode>, parent: usize, text: &str) {
    let last = nodes[parent].children.last().copied();
    if let Some(last) = last {
        if let NodeKind::Text(data) = &mut nodes[last].kind {
            data.push_str(text);
            return;
        }
    }
    let index = nodes.len();
    nodes.push(ParsedNode::new(NodeKind::Text(text.to_string())));
    nodes[index].parent = Some(parent);
    nodes[parent].children.push(index);
}

impl TreeSink for Sink {
    type Handle = usize;
    type Output = ParsedTree;
    type ElemName<'a> = OwnedElemName<'a>;

    fn finish(self) -> ParsedTree {
        ParsedTree {
            nodes: self.nodes.into_inner(),
            document: 0,
        }
    }

    fn parse_error(&self, _: std::borrow::Cow<'static, str>) {}

    fn get_document(&self) -> usize {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> OwnedElemName<'a> {
        let nodes = self.nodes.borrow();
        match &nodes[*target].kind {
            NodeKind::Element { name, .. } => OwnedElemName {
                ns: name.ns.clone(),
                local: name.local.clone(),
                marker: PhantomData,
            },
            _ => OwnedElemName {
                ns: Namespace::from(""),
                local: LocalName::from(""),
                marker: PhantomData,
            },
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> usize {
        let is_template = name.ns == ns!(html) && name.local == local_name!("template");
        let contents = is_template.then(|| self.add(NodeKind::Fragment));
        let index = self.add(NodeKind::Element { name, attrs });
        self.nodes.borrow_mut()[index].template_contents = contents;
        index
    }

    fn create_comment(&self, text: StrTendril) -> usize {
        self.add(NodeKind::Comment(text.to_string()))
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> usize {
        self.add(NodeKind::Comment(format!("?{target} {data}?")))
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        let mut nodes = self.nodes.borrow_mut();
        match child {
            NodeOrText::AppendNode(index) => {
                nodes[index].parent = Some(*parent);
                nodes[*parent].children.push(index);
            }
            NodeOrText::AppendText(text) => append_text(&mut nodes, *parent, &text),
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &usize,
        prev_element: &usize,
        child: NodeOrText<usize>,
    ) {
        if self.nodes.borrow()[*element].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        let index = self.add(NodeKind::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        });
        let mut nodes = self.nodes.borrow_mut();
        nodes[index].parent = Some(0);
        nodes[0].children.push(index);
    }

    fn get_template_contents(&self, target: &usize) -> usize {
        self.nodes.borrow()[*target]
            .template_contents
            .unwrap_or(*target)
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &usize, new_node: NodeOrText<usize>) {
        let mut nodes = self.nodes.borrow_mut();
        let parent = match nodes[*sibling].parent {
            Some(parent) => parent,
            None => return,
        };
        let index = match nodes[parent]
            .children
            .iter()
            .position(|child| child == sibling)
        {
            Some(index) => index,
            None => return,
        };
        match new_node {
            NodeOrText::AppendNode(node) => {
                nodes[node].parent = Some(parent);
                nodes[parent].children.insert(index, node);
            }
            NodeOrText::AppendText(text) => insert_text(&mut nodes, parent, index, &text),
        }
    }

    fn add_attrs_if_missing(&self, target: &usize, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        if let NodeKind::Element {
            attrs: existing, ..
        } = &mut nodes[*target].kind
        {
            for attr in attrs {
                if !existing.iter().any(|current| current.name == attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &usize) {
        let mut nodes = self.nodes.borrow_mut();
        if let Some(parent) = nodes[*target].parent.take() {
            nodes[parent].children.retain(|child| child != target);
        }
    }

    fn reparent_children(&self, node: &usize, new_parent: &usize) {
        let mut nodes = self.nodes.borrow_mut();
        let moved = std::mem::take(&mut nodes[*node].children);
        for child in moved {
            nodes[child].parent = Some(*new_parent);
            nodes[*new_parent].children.push(child);
        }
    }

    fn allow_declarative_shadow_roots(&self, _: &usize) -> bool {
        false
    }
}

fn insert_text(nodes: &mut Vec<ParsedNode>, parent: usize, index: usize, text: &str) {
    if index > 0 {
        let previous = nodes[parent].children[index - 1];
        if let NodeKind::Text(data) = &mut nodes[previous].kind {
            data.push_str(text);
            return;
        }
    }
    let created = nodes.len();
    nodes.push(ParsedNode::new(NodeKind::Text(text.to_string())));
    nodes[created].parent = Some(parent);
    nodes[parent].children.insert(index, created);
}

#[derive(Debug)]
pub(super) struct OwnedElemName<'a> {
    ns: Namespace,
    local: LocalName,
    marker: PhantomData<&'a ()>,
}

impl ElemName for OwnedElemName<'_> {
    fn ns(&self) -> &Namespace {
        &self.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.local
    }
}
