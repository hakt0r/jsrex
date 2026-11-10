use super::support::run_bounded;

/// The headless DOM installed at boot (`js/rt/web/dom.js` and the `dom/`
/// helpers). Booting the real engine proves the new fragments install cleanly and
/// cover the tree, attributes, `textContent`/`innerHTML`, the selector subset and
/// event bubbling end to end.
#[test]
fn headless_dom() {
    run_bounded("web-dom", DOM_JS);
}

const DOM_JS: &str = r##"
const body = document.body
ok(body !== null && body.tagName === "BODY", "document.body is the <body> element")
eq(document.documentElement.tagName, "HTML", "documentElement is <html>")
eq(document.head.tagName, "HEAD", "document.head is <head>")

const app = document.createElement("div")
eq(app.tagName, "DIV", "createElement tagName is uppercased")
eq(app.nodeName, "DIV", "nodeName mirrors tagName")
eq(app.localName, "div", "localName is lowercased")
app.id = "app"
app.className = "root panel"
app.setAttribute("data-role", "main")
eq(app.getAttribute("id"), "app", "id reflected into the attribute map")
eq(app.className, "root panel", "className reads the class attribute")
ok(app.hasAttribute("data-role"), "hasAttribute sees data-role")
eq(app.dataset.role, "main", "dataset reads data-* attributes")
app.dataset.count = "3"
eq(app.getAttribute("data-count"), "3", "dataset writes kebab-case attributes")
app.classList.add("active")
ok(app.classList.contains("active"), "classList.add then contains")
eq(app.classList.toggle("active"), false, "classList.toggle removes when present")
eq(app.className, "root panel", "classList.toggle rewrote the class attribute")
app.removeAttribute("data-role")
ok(!app.hasAttribute("data-role"), "removeAttribute drops the attribute")

const title = document.createElement("h1")
title.textContent = "Hello"
const text = document.createTextNode("-world")
app.appendChild(title)
app.appendChild(text)
eq(app.childNodes.length, 2, "appendChild grows childNodes")
ok(app.firstChild === title, "firstChild is the first appended node")
ok(app.firstChild.nextSibling === text, "nextSibling walks the child list")
eq(app.textContent, "Hello-world", "textContent concatenates descendants")
eq(app.children.length, 1, "children counts only elements")

const note = document.createElement("p")
note.textContent = "note"
app.insertBefore(note, title)
ok(app.firstChild === note, "insertBefore places the node before the reference")
app.removeChild(note)
ok(app.firstChild === title, "removeChild restores the order")
const replacement = document.createElement("h2")
replacement.textContent = "Hi"
app.replaceChild(replacement, title)
ok(app.firstChild === replacement, "replaceChild swaps the node in place")
eq(title.parentNode, null, "a replaced node loses its parent")

body.appendChild(app)
ok(app.parentNode === body, "appendChild sets parentNode")
ok(app.isConnected, "a node under the document is connected")

app.innerHTML = '<section id="s"><span class="a">one</span><b>two</b></section><input value="x">'
eq(app.children.length, 2, "innerHTML parses the tag subset")
const section = app.firstElementChild
eq(section.tagName, "SECTION", "innerHTML built the section element")
eq(app.querySelector("#s span.a").textContent, "one", "compound + descendant selector")
eq(app.querySelectorAll("span, b").length, 2, "querySelectorAll with a comma list")
eq(app.getElementsByTagName("b").length, 1, "getElementsByTagName")
eq(document.getElementById("s"), section, "getElementById finds a descendant")
eq(section.textContent, "onetwo", "textContent spans nested elements")
ok(section.matches("#s"), "matches a compound selector")
ok(app.firstElementChild.nextElementSibling.tagName === "INPUT", "innerHTML honours void elements (no children)")
eq(app.querySelector("span").closest("section"), section, "closest walks up to the ancestor")
eq(app.querySelector("span").closest("body"), body, "closest reaches the body")

const serialized = app.innerHTML
ok(serialized.includes('<section id="s">'), "innerHTML serialises element attributes")
ok(serialized.includes('<input value="x">'), "innerHTML serialises void elements without a closing tag")
ok(serialized.includes("</section>"), "innerHTML closes non-void elements")
eq(document.createElement("div").innerHTML, "", "a new element serialises empty")
app.innerHTML = "a &amp; b &lt;c&gt;"
eq(app.textContent, "a & b <c>", "innerHTML decodes entities into text")
eq(app.innerHTML, "a &amp; b &lt;c&gt;", "innerHTML re-encodes entities when serialising")
app.innerHTML = "<!-- gone --><em>keep</em>"
eq(app.childNodes.length, 2, "innerHTML preserves comments")
eq(app.firstChild.nodeType, 8, "a comment becomes a Comment node")
eq(app.firstChild.data, " gone ", "the comment keeps its data")
eq(app.firstElementChild.tagName, "EM", "the element after the comment is still parsed")

const fragment = document.createDocumentFragment()
fragment.appendChild(document.createElement("i"))
fragment.appendChild(document.createTextNode("t"))
eq(fragment.childNodes.length, 2, "a fragment holds children")
app.appendChild(fragment)
eq(fragment.childNodes.length, 0, "appending a fragment empties it")
eq(app.lastChild.nodeValue, "t", "fragment children move into the target")

const shell = document.createElement("button")
shell.textContent = "go"
app.appendChild(shell)
const clicks = []
app.addEventListener("click", (event) => clicks.push(["app", event.target === shell]))
body.addEventListener("click", (event) => clicks.push(["body", event.target === shell]))
shell.click()
eq(clicks.length, 2, "click bubbles to the ancestors")
eq(clicks[0][0], "app", "the target listener runs before the ancestor")
eq(clicks[1][0], "body", "bubbling reaches the body")
ok(clicks[0][1] && clicks[1][1], "event.target stays pinned to the original element")

let once = 0
shell.addEventListener("ping", () => once++, { once: true })
shell.dispatchEvent(new Event("ping"))
shell.dispatchEvent(new Event("ping"))
eq(once, 1, "a once listener fires once through DOM dispatchEvent")

let reached = 0
body.addEventListener("solo", () => reached++)
shell.dispatchEvent(new Event("solo"))
eq(reached, 0, "a non-bubbling event stays on its target")

const snapshot = app.children
app.appendChild(document.createElement("em"))
eq(snapshot.length, app.children.length - 1, "children is a static snapshot (documented deviation)")

eq(app.querySelector("div > span"), null, "the child combinator is now supported (no div here)")
ok(throwsSync(() => app.querySelector(":hover")), "an unsupported pseudo-class throws")

const clone_source = document.createElement("ul")
clone_source.setAttribute("data-list", "one")
clone_source.innerHTML = "<li class=\"a\">x</li><li>y</li>"
const shallow = clone_source.cloneNode()
ok(shallow !== clone_source, "cloneNode returns a new node")
eq(shallow.tagName, "UL", "a clone keeps the node type")
eq(shallow.getAttribute("data-list"), "one", "a clone copies attributes")
eq(shallow.childNodes.length, 0, "a shallow clone has no children")
eq(shallow.parentNode, null, "a clone starts detached")
const deep_clone = clone_source.cloneNode(true)
eq(deep_clone.childNodes.length, 2, "a deep clone copies the subtree")
eq(deep_clone.firstChild.tagName, "LI", "a deep clone keeps child node types")
ok(deep_clone.firstChild !== clone_source.firstChild, "a deep clone copies nodes, not references")
eq(deep_clone.firstChild.getAttribute("class"), "a", "a deep clone copies descendant attributes")
deep_clone.appendChild(document.createElement("li"))
eq(clone_source.childNodes.length, 2, "mutating a clone leaves the original alone")
const text_clone = document.createTextNode("hi").cloneNode()
eq(text_clone.nodeType, 3, "cloning text keeps the text node type")
eq(text_clone.data, "hi", "cloning text copies the data")

const frag = document.createDocumentFragment()
frag.appendChild(document.createElement("i"))
frag.appendChild(document.createTextNode("t"))
const frag_clone = frag.cloneNode(true)
eq(frag_clone.nodeType, 11, "a cloned fragment keeps its node type")
eq(frag_clone.childNodes.length, 2, "a deep-cloned fragment copies children")
ok(frag_clone.firstChild !== frag.firstChild, "fragment children are copied")

const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg")
eq(svg.namespaceURI, "http://www.w3.org/2000/svg", "createElementNS sets namespaceURI")
eq(svg.localName, "svg", "createElementNS keeps case outside HTML")
eq(svg.tagName, "svg", "a non-HTML tagName is not uppercased")
eq(svg.prefix, null, "an unprefixed element has a null prefix")
const use = document.createElementNS("http://www.w3.org/2000/svg", "xlink:use")
eq(use.prefix, "xlink", "createElementNS splits the prefix")
eq(use.localName, "use", "createElementNS splits the local name")
eq(use.tagName, "xlink:use", "a prefixed tagName keeps its qualifier")
eq(document.createElement("div").namespaceURI, "http://www.w3.org/1999/xhtml", "createElement uses the HTML namespace")
eq(document.createElement("DIV").localName, "div", "createElement lowercases the local name")
ok(throwsSync(() => document.createElementNS(null, "a:b")), "a prefixed name with no namespace throws")

const tpl = document.createElement("template")
ok(tpl instanceof HTMLTemplateElement, "createElement('template') builds an HTMLTemplateElement")
ok(tpl.content !== null && tpl.content.nodeType === 11, "template.content is a DocumentFragment")
tpl.innerHTML = "<p>inside</p>"
eq(tpl.childNodes.length, 0, "template children live in content, not the element")
eq(tpl.content.childNodes.length, 1, "template.innerHTML fills content")
eq(tpl.content.firstChild.tagName, "P", "parsed template content keeps node types")
eq(tpl.innerHTML, "<p>inside</p>", "template.innerHTML serialises content")
const template_clone = tpl.cloneNode(true)
eq(template_clone.content.childNodes.length, 1, "cloning a template copies content")
ok(template_clone.content.firstChild !== tpl.content.firstChild, "cloned template content is a copy")
const holder = document.createElement("div")
holder.innerHTML = "<template><b>t</b></template>"
eq(holder.firstChild.tagName, "TEMPLATE", "the parser builds a template element")
eq(holder.firstChild.content.firstChild.tagName, "B", "the parser fills template content")
eq(holder.innerHTML, "<template><b>t</b></template>", "a template round-trips through serialisation")

const sel = document.createElement("div")
sel.innerHTML = "<a id=\"one\" class=\"x\" data-k=\"Val\"></a><b class=\"y\"></b><a id=\"two\" class=\"y z\" data-k=\"value-1\"></a><c></c><d class=\"wrap\"><a id=\"inner\"></a></d>"
eq(sel.querySelectorAll("[data-k]").length, 2, "attribute presence selector")
eq(sel.querySelector("[data-k=Val]").id, "one", "attribute equality is case-sensitive by default")
eq(sel.querySelectorAll("[data-k=val i]").length, 1, "the i flag makes attribute matching case-insensitive")
eq(sel.querySelector("[data-k^=Val]").id, "one", "attribute prefix selector")
eq(sel.querySelector("[data-k$=1]").id, "two", "attribute suffix selector")
eq(sel.querySelectorAll("[class~=z]").length, 1, "attribute whitespace-list selector")
eq(sel.querySelector("[data-k|=value]").id, "two", "attribute dash-match selector")
eq(sel.querySelectorAll("[class~=y]").length, 2, "attribute list selector across elements")
eq(sel.querySelector("d > a").id, "inner", "child combinator")
eq(sel.querySelectorAll("a + b").length, 1, "adjacent-sibling combinator")
eq(sel.querySelector("b + a").id, "two", "adjacent-sibling combinator identifies the neighbour")
eq(sel.querySelectorAll("a ~ c").length, 1, "general-sibling combinator")
eq(sel.querySelectorAll("c + d").length, 1, "general-sibling combinator with an element neighbour")
eq(sel.querySelector("d a").id, "inner", "descendant combinator reaches nested elements")
eq(sel.querySelectorAll("*").length, 6, "the universal selector matches every element")
eq(sel.querySelector("*").id, "one", "the universal selector returns document order")
eq(sel.querySelector("a:first-child").id, "one", ":first-child")
eq(sel.querySelectorAll(":last-child").length, 2, ":last-child across nesting levels")
eq(sel.querySelectorAll("a:nth-child(3)").length, 1, ":nth-child with an index")
eq(sel.querySelectorAll(":not(a)").length, 3, ":not excludes the listed compounds")
eq(sel.querySelectorAll("a:not(.x)").length, 2, ":not with a compound argument")
ok(throwsSync(() => sel.querySelector("")), "an empty selector throws")

const adjacent_parent = document.createElement("div")
adjacent_parent.innerHTML = "<i id=\"m\">m</i>"
const mid = adjacent_parent.firstChild
mid.insertAdjacentHTML("beforebegin", "<u>b</u>")
mid.insertAdjacentHTML("afterend", "<u>a</u>")
eq(adjacent_parent.children.length, 3, "insertAdjacentHTML before/after grow the child list")
eq(adjacent_parent.firstChild.tagName, "U", "beforebegin inserts before the element")
eq(adjacent_parent.lastChild.tagName, "U", "afterend inserts after the element")
mid.insertAdjacentHTML("afterbegin", "<s>in</s>")
eq(mid.firstChild.tagName, "S", "afterbegin inserts the first child")
mid.insertAdjacentHTML("beforeend", "<s>end</s>")
eq(mid.lastChild.tagName, "S", "beforeend inserts the last child")
const adjacent_element = document.createElement("em")
ok(mid.insertAdjacentElement("beforebegin", adjacent_element) === adjacent_element, "insertAdjacentElement returns the node")
eq(adjacent_parent.children[1], adjacent_element, "insertAdjacentElement inserts before the element")
mid.insertAdjacentText("beforeend", "tail")
eq(mid.lastChild.nodeType, 3, "insertAdjacentText appends a text node")
ok(throwsSync(() => adjacent_parent.insertAdjacentHTML("sideways", "<i></i>")), "an invalid adjacent position throws")

const ol = document.createElement("ol")
ol.innerHTML = "<li id=\"a\">a</li><li id=\"b\">b</li><li id=\"c\">c</li>"
const b_item = ol.children[1]
const before_node = document.createElement("li")
const after_node = document.createElement("li")
b_item.before(before_node)
b_item.after(after_node)
eq(ol.children.length, 5, "before/after insert sibling elements")
eq(ol.children[1], before_node, "before inserts immediately before the node")
eq(ol.children[3], after_node, "after inserts immediately after the node")
b_item.before("t")
eq(ol.childNodes[2].nodeType, 3, "before accepts a string as a text node")
eq(ol.childNodes[2].nodeValue, "t", "the string becomes a text node")
b_item.replaceWith(document.createElement("p"))
eq(ol.querySelectorAll("p").length, 1, "replaceWith swaps the node")
eq(b_item.parentNode, null, "a replaced node loses its parent")
const p_node = ol.querySelector("p")
p_node.remove()
eq(ol.querySelectorAll("p").length, 0, "remove detaches the node")
eq(p_node.parentNode, null, "a removed node loses its parent")
const lone = document.createElement("span")
ol.appendChild(lone)
lone.replaceWith()
eq(lone.parentNode, null, "replaceWith with no nodes removes the element")
const detached = document.createElement("div")
detached.before(document.createElement("i"))
eq(detached.parentNode, null, "before on a parentless node is a no-op")

const raw_text = document.createElement("div")
raw_text.innerHTML = '<script>if (a < b) { x = "</b>" && "&amp;" }</script><style>a > b { color: red }</style>'
eq(raw_text.children.length, 2, "raw-text elements become elements, not markup")
const script = raw_text.children[0]
eq(script.tagName, "SCRIPT", "script is parsed as a raw-text element")
eq(script.childNodes.length, 1, "script content is one text node")
eq(script.textContent, 'if (a < b) { x = "</b>" && "&amp;" }', "script content is verbatim")
ok(raw_text.querySelector("b") === null, "markup inside script is not parsed")
eq(raw_text.children[1].textContent, "a > b { color: red }", "style content is verbatim")
eq(raw_text.innerHTML, '<script>if (a < b) { x = "</b>" && "&amp;" }</script><style>a > b { color: red }</style>', "raw-text content round-trips through innerHTML")
const inline_script = document.createElement("script")
inline_script.innerHTML = "a < b"
eq(inline_script.textContent, "a < b", "setting script.innerHTML is raw text")
eq(inline_script.innerHTML, "a < b", "script.innerHTML round-trips raw text")

const rcdata = document.createElement("div")
rcdata.innerHTML = '<textarea>a &amp; b <b>c</b></textarea><title>x &lt; y</title>'
const textarea = rcdata.firstChild
eq(textarea.children.length, 0, "textarea content has no child elements")
eq(textarea.textContent, "a & b <b>c</b>", "textarea decodes entities but keeps tags as text")
eq(rcdata.lastChild.textContent, "x < y", "title decodes RCDATA entities")
eq(rcdata.innerHTML, '<textarea>a &amp; b &lt;b&gt;c&lt;/b&gt;</textarea><title>x &lt; y</title>', "RCDATA round-trips through innerHTML")

const struct = document.createElement("div")
struct.innerHTML = '<p id="p1" class="a"></p><span id="s1" class="a b"></span><p id="p2">x</p><span id="s2"></span><p id="p3"></p><em id="only"></em>'
eq(struct.querySelector("p:first-of-type").id, "p1", ":first-of-type")
eq(struct.querySelector("p:last-of-type").id, "p3", ":last-of-type")
eq(struct.querySelector("span:nth-of-type(2)").id, "s2", ":nth-of-type with an index")
eq(struct.querySelectorAll("p:nth-of-type(odd)").length, 2, ":nth-of-type with odd")
eq(struct.querySelectorAll(":only-of-type").length, 1, ":only-of-type")
eq(struct.querySelector(":only-of-type").id, "only", ":only-of-type identifies the lone element")
ok(struct.querySelector(":only-child") === null, ":only-child rejects a multi-child parent")
const solo_parent = document.createElement("div")
solo_parent.innerHTML = '<b id="solo"></b>'
eq(solo_parent.querySelector("b:only-child").id, "solo", ":only-child")
ok(struct.querySelector("p#p1:empty") !== null, ":empty matches an element without children")
ok(struct.querySelector("p#p2:empty") === null, ":empty rejects text content")
ok(document.querySelector(":root") === document.documentElement, ":root is the documentElement")
eq(struct.querySelectorAll(":is(p, span)").length, 5, ":is matches any listed compound")
eq(struct.querySelector(":where(#p1, #p3)").id, "p1", ":where returns document order")
eq(struct.querySelectorAll(":where(#p1, #p3)").length, 2, ":where matches every listed compound")
eq(struct.querySelectorAll("p:not(:first-of-type)").length, 2, ":not accepts a functional argument")
ok(throwsSync(() => struct.querySelector(":has(p)")), ":has remains unsupported")
eq(struct.getElementsByClassName("a").length, 2, "getElementsByClassName matches a class")
eq(struct.getElementsByClassName("a b").length, 1, "getElementsByClassName requires every listed class")
eq(struct.getElementsByClassName("missing").length, 0, "getElementsByClassName returns an empty list")
eq(struct.childElementCount, 6, "childElementCount counts element children")

const table_host = document.createElement("div")
table_host.innerHTML = "<table><tr><td>x"
eq(table_host.querySelector("table > tbody > tr > td").textContent, "x", "table parsing inserts the implied tbody/tr/td")
eq(table_host.querySelector("table > tbody").parentNode.localName, "table", "tbody is a direct child of table")
eq(table_host.querySelectorAll("table, tbody, tr, td").length, 4, "implied table elements appear exactly once")

const paragraph_host = document.createElement("div")
paragraph_host.innerHTML = "<p id=\"p\">one<div id=\"block\">two</div>"
eq(paragraph_host.querySelector("#p").textContent, "one", "an unclosed <p> keeps only its own text")
eq(paragraph_host.querySelector("#p div"), null, "the block element is not nested inside <p>")
eq(paragraph_host.lastElementChild.id, "block", "the block closes <p> and becomes its sibling")

const entity_host = document.createElement("div")
entity_host.innerHTML = "&copy; &#65; &#x1F600; &amp;"
eq(entity_host.textContent, "\u00a9 A \u{1F600} &", "named and numeric entities decode in text")
eq(entity_host.children.length, 0, "entities do not create elements")

const malformed_host = document.createElement("div")
malformed_host.innerHTML = "<div><p>unclosed <b>x</div>tail"
eq(malformed_host.querySelector("b").textContent, "x", "malformed markup recovers the open elements")
eq(malformed_host.textContent, "unclosed xtail", "recovered text lands after the unclosed elements")

const raw_host = document.createElement("div")
raw_host.innerHTML = "<script>if (a < b) x = '&amp;'</script><style>a > b {}</style>"
eq(raw_host.children[0].textContent, "if (a < b) x = '&amp;'", "native parsing keeps script content raw")
eq(raw_host.children[1].textContent, "a > b {}", "native parsing keeps style content raw")

const parsed_document = new DOMParser().parseFromString('<div id="d">a &amp; b</div>', 'text/html')
eq(parsed_document.getElementById("d").textContent, "a & b", "DOMParser builds an HTML document")
eq(parsed_document.body.localName, "body", "DOMParser inserts the implied body")
const xml = new XMLSerializer().serializeToString(parsed_document)
ok(xml.includes('<div id="d">a &amp; b</div>'), "XMLSerializer round-trips the parsed document")
ok(throwsSync(() => new DOMParser().parseFromString('<a/>', 'text/xml')), "an unimplemented XML parser reports a SyntaxError")

const created = document.implementation.createHTMLDocument("Title")
eq(created.head.querySelector("title").textContent, "Title", "createHTMLDocument installs the title")

const depth_bomb = "<div>".repeat(600) + "x" + "</div>".repeat(600)
ok(throwsSync(() => malformed_host.innerHTML = depth_bomb), "a depth bomb is rejected as an error value")
const oversized = "x".repeat(4 * 1024 * 1024 + 1)
ok(throwsSync(() => malformed_host.innerHTML = oversized), "an oversized HTML input is rejected as an error value")

const outer_host = document.createElement("div")
outer_host.innerHTML = "<i id=\"old\">old</i>"
outer_host.firstElementChild.outerHTML = "<b id=\"new\">new</b>"
eq(outer_host.querySelector("#old"), null, "outerHTML replaces the element")
eq(outer_host.querySelector("#new").textContent, "new", "outerHTML inserts the parsed replacement")
"##;
