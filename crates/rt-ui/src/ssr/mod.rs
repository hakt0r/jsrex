//! The server-side rendering bridge.
//!
//! A vnode tree — the native analogue of what an `html` template produces in
//! `js/rt/ui.js` — renders to an HTML string with no browser, no DOM and no
//! engine. This is the native counterpart of the JS `render()`, which delegates
//! to the vendored `preact-render-to-string`; the two agree on the rules that
//! matter (attribute names, escaping, void elements) so a page can be rendered
//! either side of the boundary.
//!
//! It is pure Rust and dependency-free, so it also works where no engine is
//! embedded, e.g. generating a page in a build step or a server worker.
//!
//! ```
//! use rt_ui::{render_to_string, Element, VNode};
//!
//! let page = Element::new("h1")
//!     .child(VNode::text("hi"))
//!     .into_vnode();
//! assert_eq!(render_to_string(&page), "<h1>hi</h1>");
//! ```
//!
//! Split by concern: [`vnode`] is the model, [`escape`] the escaping, and
//! [`render`] the writer.

mod escape;
mod render;
mod vnode;

pub use escape::{escape_attr, escape_text};
pub use render::render_to_string;
pub use vnode::{AttrValue, Element, VNode};
