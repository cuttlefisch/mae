//! The link policy: what a link may point at, and what it shows when it may
//! not (ADR-112 D3).

use super::build::{trim_text, Builder, Mode};
use super::objects::name_key;
use super::tree::{push, text, Attr, Element, Node, Tag};
use crate::kind::SyntaxKind::*;
use crate::kind::SyntaxNode;
use crate::link_grammar::{classify_link, LinkKind};
use crate::semantics::plain;
use crate::views::{Link, LinkFormat};
use crate::Span;

/// The schemes an external link may have (ADR-112 D3).
const SCHEMES: &[&str] = &["http", "https", "mailto"];

/// Bytes kept as they are in a URL; every other byte is percent-encoded.
fn url_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if url_safe(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The allowlisted scheme `url` starts with (ASCII case-insensitive, at
/// byte 0: a leading blank or control character is not skipped), lower case.
fn scheme(url: &str) -> Option<&'static str> {
    let (s, rest) = url.split_once(':')?;
    let s = SCHEMES.iter().find(|k| k.eq_ignore_ascii_case(s))?;
    (!rest.is_empty()).then_some(*s)
}

/// `url` as an external link target, if it is one: an `http:`, `https:`
/// or `mailto:` URL with something after the scheme, the scheme lower-cased
/// and every byte outside RFC 3986's unreserved, reserved and `%` set
/// percent-encoded (spaces, quotes, `<`, `>`, backslashes, controls,
/// non-ASCII). `None` for anything else.
pub fn safe_external_url(url: &str) -> Option<String> {
    let s = scheme(url)?;
    Some(format!("{s}:{}", percent_encode(&url[s.len() + 1..])))
}

/// A resolver-supplied href, if it is safe: an `http:`, `https:` or
/// `mailto:` URL, or a reference with NO scheme (its first segment, before
/// `/`, `?` or `#`, holds no `:`) that is neither protocol-relative
/// (`//host`) nor only a fragment (`#x`, which names this page).
/// Refused (`None`), rather than repaired, when empty or when it holds
/// anything a URL must percent-encode (blanks, which a browser strips;
/// quotes; `\`, which a browser reads as `/`; controls; non-ASCII): the
/// caller supplies URLs, already encoded.
///
/// Also refused: a character reference, `&#` or `&NAME;` with NAME letters
/// and digits (`javascript&#58;…`, `&colon;`, `&amp;`). This crate's HTML
/// escapes every `&`, so none is decoded here, but a hast consumer that
/// serialises attribute values without escaping `&` would let the browser
/// decode one into a scheme. A plain query (`?a=1&b=2`) is not affected.
pub fn safe_resolver_href(href: &str) -> Option<String> {
    if href.is_empty() || !href.bytes().all(url_safe) || has_char_ref(href) {
        return None;
    }
    if scheme(href).is_some() {
        return safe_external_url(href);
    }
    let first = href.split(['/', '?', '#']).next().unwrap_or("");
    // `#x` alone is a same-page anchor, which only the page may name: the
    // resolver cannot know it exists.
    let ok = !href.starts_with("//") && !href.starts_with('#') && !first.contains(':');
    ok.then(|| href.to_string())
}

/// Whether `s` holds `&#` or `&NAME;` (NAME letters and digits).
fn has_char_ref(s: &str) -> bool {
    s.match_indices('&').any(|(i, _)| {
        let rest = &s[i + 1..];
        let name = rest.len()
            - rest
                .trim_start_matches(|c: char| c.is_ascii_alphanumeric())
                .len();
        rest.starts_with('#') || (name > 0 && rest[name..].starts_with(';'))
    })
}

/// A src block's or inline src's language name usable in a class:
/// `[A-Za-z0-9][A-Za-z0-9_+#.-]*`, at most 32 bytes.
pub fn is_valid_language(lang: &str) -> bool {
    token(lang, 32, b"_+#.-")
}

/// A special block's name: `[A-Za-z0-9][A-Za-z0-9_-]*`, at most 64 bytes.
pub(crate) fn is_valid_block_name(name: &str) -> bool {
    token(name, 64, b"_-")
}

/// Whether a special block's parameters may be emitted as `data-org-params`:
/// trimmed, non-empty, at most 512 bytes, with no control characters. The
/// value is plain text (escaped like any attribute), never markup.
/// `Block::parameters` already trims and never returns an empty string; the
/// first two conditions hold the attribute's grammar whatever the parser gives.
pub(crate) fn is_valid_block_params(params: &str) -> bool {
    !params.is_empty()
        && params.len() <= 512
        && params.trim() == params
        && !params.chars().any(char::is_control)
}

fn token(s: &str, max: usize, extra: &[u8]) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

/// The extensions an image link may end in: ox-html's
/// `org-html-inline-image-rules` (Org 9.7, ox-html.el), the same list for
/// its `file`, `http` and `https` rules, matched in any case as
/// `org-export-inline-image-p` matches (`case-fold-search` t). Unlike
/// Org's unanchored regexp (which takes `x.png.txt` for an image), the
/// extension must END the name (registered: `image-extension`).
const IMAGE_EXTENSIONS: &[&str] = &["jpeg", "jpg", "png", "gif", "svg", "webp", "avif"];

/// Whether a file name's last segment ends in an image extension.
fn has_image_extension(name: &str) -> bool {
    let last = name.rsplit('/').next().unwrap_or("");
    last.rsplit_once('.')
        .is_some_and(|(_, ext)| IMAGE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// Whether an external URL's path (before its query and fragment) names an
/// image.
fn is_image(url: &str) -> bool {
    has_image_extension(url.split(['?', '#']).next().unwrap_or(""))
}

/// The NAME of a link a resolver's [`super::Resolver::attachments`] may
/// hold: a link of Org's `attachment` type (written exactly so: Org's type
/// is case-sensitive, and `org-attach-expand-links` expands no other
/// spelling) or `file` type (`file:`, `file+APP:` in any case, as
/// `org-element-link-parser` folds them, or a file name) that has no
/// `::search` option (Org's export of `[[file:x.png::3]]` fails to resolve
/// it, or drops it with broken links allowed, and the host has no anchor in
/// a file to offer).
fn file_name(class: &crate::SemanticLink) -> Option<&str> {
    if class.kind != LinkKind::Other || class.search.is_some() {
        return None;
    }
    let t = class.target.as_str();
    let name = if let Some(rest) = t.strip_prefix(crate::semantics::attach::ATTACHMENT_SCHEME) {
        rest
    } else if crate::link_grammar::is_file_name(t) {
        t
    } else {
        let (scheme, rest) = t.split_once(':')?;
        let s = scheme.to_ascii_lowercase();
        if s != "file" && !s.starts_with("file+") {
            return None;
        }
        rest
    };
    Some(name)
}

/// An `<img>`.
struct Image {
    src: String,
    alt: String,
    width: Option<u32>,
    height: Option<u32>,
}

/// What a link becomes.
enum Target {
    /// `<a href>`, with KB metadata for a KB link.
    Href(String, Option<Box<crate::SemanticLink>>),
    Image(Image),
    /// A file link the resolver resolved: its URL and NAME.
    File(String, String),
    /// A file link the resolver did not resolve: its state and NAME.
    Attachment(&'static str, String),
    /// An `id:` link to a node in the bin: the title it had (ADR-125 D6).
    Deleted(String),
    /// No target: the description, or the placeholder.
    None,
    /// Shown as plain text (a link inside another link's description).
    Plain,
}

impl Builder<'_> {
    /// The rendered description of `link` (its objects), trimmed. A link
    /// nested in it (inside emphasis, as Org allows) shows its text under
    /// the same policy but is no `<a>`, and a footnote reference in it
    /// shows nothing: the outer `<a>` must hold no other.
    fn description(&mut self, link: &Link) -> Vec<Node> {
        let mut out = Vec::new();
        let outer = std::mem::replace(&mut self.in_link, true);
        self.parts(link.description().unwrap_or_default(), false, &mut out);
        self.in_link = outer;
        trim_text(&mut out);
        out
    }

    pub fn link(&mut self, n: &SyntaxNode, out: &mut Vec<Node>) {
        let Some(link) = Link::cast(n.clone()) else {
            return;
        };
        if link.is_radio() {
            return self.radio_link(&link, out);
        }
        if self.slugging {
            // A slug depends on the text alone: a link is its description
            // as rendered, and a link without one adds nothing (what it
            // shows then comes from the resolver or the page).
            let desc = self.description(&link);
            desc.into_iter().for_each(|d| push(out, d));
            return;
        }
        if self.in_value {
            // In a property value only a bracket link is a link: another is
            // its text, as a link nested in a description is. A bracket
            // link's description renders as anywhere.
            let plain = self.in_link || !is_bracket(n);
            let outer = std::mem::replace(&mut self.in_link, plain);
            self.in_value = false;
            self.link(n, out);
            self.in_value = true;
            self.in_link = outer;
            return;
        }
        let class = match self.semantic_link(Span::of(n).start) {
            Some(l) => l.clone(),
            None => fallback(&link),
        };
        // What the link shows is only ever RENDERED text (ADR-112 D3, review
        // B1): its description as rendered, and when that is empty (it had
        // none, or every object in it is hidden) what a link without one
        // shows. Never the description's source text, which would spell out
        // an inline src block, a call or an export snippet the export hides.
        let mut desc = self.description(&link);
        if desc.is_empty() {
            // The store form's description, `D` of `[[T|D]]` (ADR-030): part
            // of the path, never parsed as objects, so it holds no construct
            // to hide. Read from the path alone, not from the semantics'
            // `description`, which is the bracket description's plain text.
            if let Some(d) = fallback(&link).description.filter(|d| !d.is_empty()) {
                desc = vec![text(&d)];
            }
        }
        // Org's image rule reads the link's contents, not what they render
        // to: a description that renders empty still makes it a link.
        let no_desc = desc.is_empty() && link.description().is_none() && !self.in_link;
        let target = self.link_target(class, no_desc);
        let shown = match &target {
            _ if !desc.is_empty() => desc,
            // Search text is what the page shows: a web link without a
            // description shows its URL there (its address, for mailto), so
            // it is text in its place. Every other link without one (a KB
            // link, a file, a heading) shows what only a resolver or the
            // page around it supplies, and is no text.
            Target::Href(h, None) if self.mode == Mode::Text && !h.starts_with('#') => {
                vec![text(h.strip_prefix("mailto:").unwrap_or(h))]
            }
            _ if self.mode == Mode::Text => desc,
            Target::Href(h, Some(l)) => self.resolved_text(h, l),
            // A same-page link shows what it lands on: the heading's title as
            // rendered (Org shows its number or title), never its own path.
            Target::Href(h, None) if h.starts_with('#') => self.local_text(h),
            Target::Href(h, None) => vec![text(h.strip_prefix("mailto:").unwrap_or(h))],
            Target::File(_, name) | Target::Attachment(_, name) => vec![text(name)],
            Target::Deleted(title) if !title.is_empty() => vec![text(title)],
            _ => self.placeholder(),
        };
        let target = match target {
            // Nested in another link's description: its text, unlinked.
            Target::Href(..) if self.in_link => Target::Plain,
            t => t,
        };
        push(out, link_element(target, shown));
    }

    fn placeholder(&self) -> Vec<Node> {
        if self.mode == Mode::Text {
            return Vec::new();
        }
        vec![text(&self.resolver.placeholder)]
    }

    /// A resolved KB link without a description: the resolver's title; for
    /// a link landing on this page, what it lands on; else the placeholder.
    /// Never the target as written: it is source text.
    fn resolved_text(&self, href: &str, l: &crate::SemanticLink) -> Vec<Node> {
        let title = self
            .resolver
            .targets
            .get(&l.target)
            .and_then(|r| r.title.clone());
        match title {
            Some(t) => vec![text(&t)],
            None if href.starts_with('#') => self.local_text(href),
            None => self.placeholder(),
        }
    }

    /// What a same-page anchor `#ID` lands on, as rendered: a heading's or
    /// a KB item's title, which the page shows (`Table::shown`); the
    /// placeholder anywhere else, a dedicated target included, whose name
    /// Org never shows.
    fn local_text(&self, href: &str) -> Vec<Node> {
        let id = href.strip_prefix('#').unwrap_or(href);
        match self.previous().shown.get(id).filter(|s| !s.is_empty()) {
            Some(s) => vec![text(s)],
            None => self.placeholder(),
        }
    }

    fn link_target(&mut self, class: crate::SemanticLink, no_desc: bool) -> Target {
        match class.kind {
            LinkKind::Web | LinkKind::Mailto => match safe_external_url(&class.target) {
                Some(u) if no_desc && self.opts.images && u.starts_with("http") && is_image(&u) => {
                    let alt = u.rsplit('/').next().unwrap_or("").to_string();
                    Target::Image(Image {
                        src: u,
                        alt,
                        width: None,
                        height: None,
                    })
                }
                Some(u) => Target::Href(u, None),
                None => Target::None,
            },
            LinkKind::Kb => self.kb_target(class),
            LinkKind::Heading => self.local_target(|t| t.titles.get(&class.target).cloned()),
            LinkKind::CustomId => self.local_target(|t| t.custom_ids.get(&class.target).cloned()),
            LinkKind::Other if !self.in_link => self.file_target(&class, no_desc),
            _ => Target::None,
        }
    }

    /// An attachment or file link, as the resolver's
    /// [`super::Resolver::attachments`] says (ADR-115 E3). Resolved: `<img>`
    /// for an image link (no description, an image extension; its `alt` the
    /// NAME's last segment, as ox-html's `file-name-nondirectory`), else a
    /// link to the URL, as ox-html links a file. The labelled placeholder
    /// for any other state; an unresolved link when the target is not
    /// there, is no file link, or its URL is refused.
    fn file_target(&self, class: &crate::SemanticLink, no_desc: bool) -> Target {
        let Some(name) = file_name(class) else {
            return Target::None;
        };
        match self.resolver.attachments.get(&class.target) {
            Some(super::AttachmentState::Resolved(file)) => match safe_resolver_href(&file.url) {
                Some(src) if no_desc && has_image_extension(name) => Target::Image(Image {
                    src,
                    alt: name.rsplit('/').next().unwrap_or("").to_string(),
                    width: file.width,
                    height: file.height,
                }),
                Some(href) => Target::File(href, name.to_string()),
                None => Target::None,
            },
            Some(state) => Target::Attachment(state.as_str(), name.to_string()),
            None => Target::None,
        }
    }

    /// A same-page anchor, if the page has it (never in titles: they may be
    /// shown on another page).
    fn local(&self, find: impl FnOnce(&super::build::Table) -> Option<String>) -> Option<String> {
        if self.mode == Mode::Meta {
            return None;
        }
        find(self.previous())
    }

    fn local_target(&self, find: impl FnOnce(&super::build::Table) -> Option<String>) -> Target {
        self.local(find)
            .map_or(Target::None, |id| Target::Href(format!("#{id}"), None))
    }

    /// A KB link's target. Its `#fragment` names a heading by its title
    /// (ADR-030): it becomes the heading's `h-` anchor ([`super::heading_anchor`]
    /// of the fragment, [`super::slug`] being idempotent), appended to the
    /// resolver's href (percent-encoded: a slug may hold non-ASCII
    /// letters, and a browser decodes a fragment before matching an id),
    /// unless that href already has a fragment, which wins. On this page it
    /// lands on that heading when the page has it, and on the node's own
    /// anchor when it does not (never dropped silently). A fragment with no
    /// letter or digit names nothing.
    ///
    /// A fragment holding a macro names the heading by its title as the
    /// page with the heading renders it, which depends on that page's
    /// templates: on this page it is expanded with this page's; to another
    /// page the link goes to the node alone, with a
    /// [`super::RenderDiagnostic::FragmentMacro`].
    fn kb_target(&mut self, l: crate::SemanticLink) -> Target {
        if !crate::link_grammar::rejected_query_keys(&l.path).is_empty() {
            let d = super::RenderDiagnostic::LinkAttribute(l.span);
            self.diagnostics.push(d);
        }
        let heading = match l.fragment.as_deref() {
            Some(f) if f.contains("{{{") && self.on_page(&l.target) => self
                .expand_fragment(f)
                .and_then(|f| self.fragment_anchor(&f)),
            Some(f) if f.contains("{{{") => {
                let d = super::RenderDiagnostic::FragmentMacro(l.span);
                self.diagnostics.push(d);
                None
            }
            Some(f) => self.fragment_anchor(f),
            None => None,
        };
        // Org's `::#CUSTOM_ID` search option (ADR-119 D5): the anchor that
        // CUSTOM_ID has on the page the link resolves to, when it is there;
        // otherwise the page alone. It wins over a `#fragment`.
        let custom = l
            .search
            .as_deref()
            .and_then(|s| s.strip_prefix('#'))
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        if let Some(r) = self.resolver.targets.get(&l.target) {
            if let Some(href) = safe_resolver_href(&r.href) {
                let anchor = custom.as_ref().and_then(|c| r.custom_ids.get(c));
                let href = match anchor.or(heading.as_ref()) {
                    Some(a) if !href.contains('#') => format!("{href}#{}", percent_encode(a)),
                    _ => href,
                };
                return Target::Href(href, Some(Box::new(l)));
            }
        }
        // Unresolved: a node on this page, or (Org's fuzzy search, for a
        // link without `id:`) a target or headline of this page.
        let target = l.target.clone();
        let fuzzy = !l.path.to_ascii_lowercase().starts_with("id:");
        match self
            .local(|t| {
                let node = t.nodes.get(&target)?;
                let anchor = custom.as_ref().and_then(|c| t.custom_ids.get(c));
                Some(match (anchor, &heading) {
                    (Some(a), _) => a.clone(),
                    (None, Some(h)) if t.headings.contains(h) => h.clone(),
                    _ => node.clone(),
                })
            })
            .or_else(|| {
                fuzzy
                    .then(|| {
                        self.local(|t| {
                            t.targets
                                .get(&name_key(&target))
                                .or_else(|| t.titles.get(&target))
                                .cloned()
                        })
                    })
                    .flatten()
            }) {
            Some(h) => Target::Href(format!("#{h}"), Some(Box::new(l))),
            None if fuzzy => Target::None,
            // A target the resolver lists is live, even when its href was
            // refused: never read as deleted.
            None if self.resolver.targets.contains_key(&target) => Target::None,
            None => match self.resolver.deleted.get(&target) {
                Some(title) => Target::Deleted(title.clone()),
                None => Target::None,
            },
        }
    }

    fn radio_link(&mut self, link: &Link, out: &mut Vec<Node>) {
        let desc = self.description(link);
        let key = name_key(&link.description_text().unwrap_or_default());
        match self.local(|t| t.radios.get(&key).cloned()) {
            Some(h) if !self.in_link => {
                let a = Element::new(Tag::A)
                    .class("org-radio")
                    .attr(Attr::Href, format!("#{h}"));
                push(out, a.with(desc).into());
            }
            _ => desc.into_iter().for_each(|d| push(out, d)),
        }
    }

    /// A `#+TRANSCLUDE:` line: a link to its member.
    pub fn transclusion(&mut self, n: &SyntaxNode, t: &crate::Transclusion) -> Vec<Node> {
        let value = n
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == VALUE);
        if let Some(v) = value.filter(|v| v.text().trim_start().starts_with("[[")) {
            let base = usize::from(v.text_range().start());
            let tree = crate::green::objects(v.text(), PARAGRAPH);
            if let Some(l) = tree.descendants().find(|c| c.kind() == LINK) {
                let mut out = Vec::new();
                self.with_base(base, |b| b.link(&l, &mut out));
                return out;
            }
        }
        let resolved = self.resolver.targets.get(&t.member);
        let href = resolved.and_then(|r| safe_resolver_href(&r.href));
        match href {
            Some(h) => {
                let shown = resolved
                    .and_then(|r| r.title.clone())
                    .unwrap_or(t.member.clone());
                let a = Element::new(Tag::A).class("org-link").attr(Attr::Href, h);
                vec![a.with(vec![text(&shown)]).into()]
            }
            None => {
                let span = Element::new(Tag::Span).class("org-unresolved");
                vec![span.with(self.placeholder()).into()]
            }
        }
    }
}

fn link_element(target: Target, shown: Vec<Node>) -> Node {
    match target {
        Target::Href(href, kb) => {
            let mut a = Element::new(Tag::A)
                .class("org-link")
                .attr(Attr::Href, href);
            if let Some(l) = kb {
                a = kb_attrs(a, &l);
            }
            a.with(shown).into()
        }
        Target::File(href, _) => Element::new(Tag::A)
            .class("org-link")
            .attr(Attr::Href, href)
            .with(shown)
            .into(),
        Target::Image(img) => {
            let mut e = Element::new(Tag::Img)
                .attr(Attr::Src, img.src)
                .attr(Attr::Alt, img.alt);
            if let Some(w) = img.width {
                e = e.attr(Attr::Width, w.to_string());
            }
            if let Some(h) = img.height {
                e = e.attr(Attr::Height, h.to_string());
            }
            e.into()
        }
        Target::Attachment(state, _) => Element::new(Tag::Span)
            .class("org-attachment")
            .attr(Attr::DataState, state)
            .with(shown)
            .into(),
        Target::Deleted(_) => Element::new(Tag::Span)
            .class("org-unresolved")
            .attr(Attr::DataState, "deleted")
            .with(shown)
            .into(),
        Target::None => Element::new(Tag::Span)
            .class("org-unresolved")
            .with(shown)
            .into(),
        Target::Plain => Element::new(Tag::Span).with(shown).into(),
    }
}

/// `data-org-*` from a KB link's query: each value as the semantics read
/// it, but none whose written value is refused (a relation of another
/// shape, a weight or confidence that is no finite number;
/// `kb_target` reports them).
fn kb_attrs(a: Element, l: &crate::SemanticLink) -> Element {
    let rejected = crate::link_grammar::rejected_query_keys(&l.path);
    let mut a = a;
    if !rejected.contains(&"rel") && crate::link_grammar::is_valid_rel(&l.rel) {
        a = a.attr(Attr::DataOrgRel, l.rel.clone());
    }
    if !rejected.contains(&"w") {
        a = a.attr(Attr::DataOrgW, format!("{}", l.weight));
    }
    if !rejected.contains(&"c") {
        a = a.attr(Attr::DataOrgC, format!("{}", l.confidence));
    }
    a
}

/// A link the semantics did not read (a value they exclude, an alias):
/// classified with the default link types.
fn fallback(link: &Link) -> crate::SemanticLink {
    let path = plain::link_path_buffer(link.syntax()).unwrap_or_default();
    let c = classify_link(&path);
    crate::SemanticLink {
        from: None,
        kind: c.kind,
        path: plain::link_path(link.syntax()).unwrap_or_default(),
        target: c.target,
        fragment: c.fragment,
        search: c.search,
        rel: c.rel,
        weight: c.weight,
        confidence: c.confidence,
        attrs: c.attrs,
        description: c.description,
        span: Span::of(link.syntax()),
        attach_dir: None,
        attach_id: None,
    }
}

/// Whether a link is a bracket link (the only links in a property value).
pub(crate) fn is_bracket(n: &SyntaxNode) -> bool {
    Link::cast(n.clone()).is_some_and(|l| l.format() == LinkFormat::Bracket)
}
