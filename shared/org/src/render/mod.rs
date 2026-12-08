//! Renderers (ADR-112 D3): functions of the tree and its [`Semantics`].
//!
//! One builder ([`render`]) turns a document into a host-neutral element
//! tree ([`Node`]); HTML ([`to_html`]), hast JSON ([`to_hast`]) and search
//! text ([`text`]) are readings of that tree, so they cannot disagree about
//! what is shown. The org source a node is edited in is [`node_source`].
//!
//! The guarantees, each pinned by `tests/render_*.rs`:
//! - **Closure.** Every `href` is a [`Resolver`]-supplied target (validated:
//!   no scheme but `http`, `https` or `mailto`, never protocol-relative), an
//!   `http:`/`https:`/`mailto:` URL, or `#ID` of an id in the same output.
//!   Any other link renders as its description, or as
//!   [`Resolver::placeholder`] when it has none — never as its target, but
//!   for an attachment or file link the host has a state for
//!   ([`Resolver::attachments`]), which shows its NAME (ADR-115 D6), and
//!   for an `id:` link to a node in the bin ([`Resolver::deleted`]), which
//!   shows the title it had (ADR-125 D6). An `src` is an
//!   `http:`/`https:` URL, only with [`RenderOptions::images`], or a
//!   [`ResolvedAttachment::url`] validated as a resolver href.
//! - **Allowlist by construction.** Tags and attributes are the enums
//!   [`Tag`] and [`Attr`] ([`ATTRIBUTES`] says which tag carries which), and
//!   every attribute value is validated or built by this module. No raw
//!   HTML in any form passes: `#+HTML:`, export snippets and export blocks
//!   are never rendered, and affiliated `#+ATTR_*` keywords are not read.
//! - **Unrendered regions contribute nothing.** The renderer skips exactly
//!   what [`Semantics::unrendered`] lists (the decision `semantics()` made,
//!   reused, never re-derived), and draws footnotes only from
//!   [`Semantics::footnotes`].
//! - **What Org's export removes for babel's `:exports` is not rendered.**
//!   A src block, inline src block or existing results that `:exports`
//!   removes (resolved as Org resolves it: the block, `#+HEADER:`,
//!   inherited `header-args[:LANG]` properties and `#+PROPERTY:`; never
//!   evaluated) is skipped. This decision is the renderer's, as it is
//!   export's in Org: [`Semantics`] still reads such an element.
//! - **Hidden means hidden.** A skipped element takes everything attached
//!   to it: its affiliated keywords (a `#+CAPTION:`, and the targets and
//!   footnote references in one) are not rendered, anchored or numbered.
//! - **Deterministic.** The same document, semantics, options and resolver
//!   give the same tree, byte for byte, natively and in WASM.
//! - **Macros.** What renders is the document as Org's export reads it:
//!   its macros expanded as `org-export-as` expands them (COMMENT subtrees
//!   dropped first, templates collected, each macro replaced where Org
//!   finds one; after babel, each results macro it keeps replaced by its
//!   argument), then the expanded text parsed again. Whatever an expansion
//!   makes (a comment, a COMMENT headline, a `:noexport:` tag, an inline
//!   src block a later `}` completes) is read as Org reads it. Where Org's
//!   export would fail (an undefined macro, a circular expansion) or MAE
//!   cannot expand from the text alone (an `(eval …)` template, a lookup
//!   outside the file) or within a bound linear in the source, the render
//!   is EMPTY but for a [`RenderDiagnostic::MacroFailed`]. Every span still
//!   points into the source; a render node is a source node (matched by
//!   place, never by an id an expansion may have made). A heading's anchor
//!   is made from its title as shown, so one whose title holds a macro
//!   depends on the `#+MACRO:` lines; a KB link fragment holding a macro
//!   is expanded with its own page's macros, and to another page goes to
//!   the node alone ([`RenderDiagnostic::FragmentMacro`]). [`Semantics`]
//!   stays the source's: links an expansion makes are rendered and
//!   resolved, but are not in it (registered: `macros`).
//!
//! Per construct (what is shown, and what is deliberately not):
//!
//! | Construct | Rendered as |
//! |---|---|
//! | headline | `<section class="org-section org-level-N">` (with `id` = the node's or custom id under [`HeadlineIds::Explicit`]) holding `<hN id="h-SLUG">` (`h--untitled` for a title with no letter or digit, a repeat `h-SLUG--2`, `--3`, …; h6 below 6; see [`heading_anchor`] and [`slug`]: the title as rendered inline-only (its macros expanded), babel objects dropped, its letters and digits of any script case-folded by Emacs's table): TODO keyword `<span class="org-todo">` (+ `org-done`), priority `<span class="org-priority">`, title, tags `<span class="org-tags">` of `<span class="org-tag">` |
//! | headline deeper than [`RenderOptions::headline_levels`] | as Org's export renders a low-level headline: a list item. A run of such sibling headlines is one `<ul class="org-headlines">`; each is `<li class="org-headline org-level-N">` (with the section's `id`) holding `<div class="org-headline-title" id="h-SLUG">` (the headline's line, as in a heading) and then its section and sub-headlines. Off by default: every level a heading |
//! | section, zeroth section | its elements, unwrapped |
//! | paragraph | `<p>` |
//! | bold, italic, underline, strike-through | `<strong>`, `<em>`, `<span class="org-underline">`, `<del>` |
//! | code, verbatim | `<code>`, `<code class="org-verbatim">` (contents verbatim) |
//! | link | see Closure; a KB link carries `data-org-rel`/`-w`/`-c` |
//! | attachment or file link (`attachment:`, or Org's `file` type: `file:`, `file+APP:`, a file name, without `::search`) | as [`Resolver::attachments`] says. Resolved: `<img src alt>` (`alt` the name's last segment; `width`/`height` when known) for one without a description whose name ends in `jpeg jpg png gif svg webp avif` (any case), else `<a class="org-link" href>` showing its description, or its NAME without one. Any other state: `<span class="org-attachment" data-state="missing\|forbidden\|too_large\|unsupported">` showing the same. Not in the map: an unresolved link |
//! | plain list | `<ul>`/`<ol>` of `<li>` (`value` from `[@N]`), `<dl>` of `<dt>`/`<dd>` when the first item has a tag; checkbox `<code class="org-checkbox">[X]</code>` |
//! | table | `<table>`; the first row group is `<thead>` (`<th scope="col">`) when a rule separates it from another group (Org's rule); each later group a `<tbody>`; `#+TBLFM` omitted; a table.el table `<pre class="org-table-el">`. Org's special rows (a `/` column-group row, a row of only `<l>`/`<r>`/`<c>`/`<N>` cookies and empty cells, a `^ _ $ !` row in a table with a special column) and its special column (every first cell empty or one of `/ # ! $ * _ ^`) are dropped before the header is found, as ox drops them; column groups are not rendered as `<colgroup>` |
//! | quote, center, special, dynamic block | `<blockquote>`, `<div class="org-center">`, `<div class="org-special-block" data-org-block data-org-params>` (the parameters as plain text, only when the name is valid), `<div class="org-dynamic-block">` |
//! | verse block | `<p class="org-verse">`, lines joined by `<br>`; the indentation all its non-blank lines share removed (Org's `org-remove-indentation`), the rest as no-break spaces, one per column |
//! | src, example block, fixed width | `<pre class="org-src|org-example|org-fixed-width"><code>`, verbatim (Org's comma escapes removed; `: ` prefixes removed); src gets `language-L` for a valid language name. Never highlighted, never evaluated. A src block whose `:exports` is `none` or `results` is not rendered, nor are the existing results (`#+RESULTS:`) of one whose `:exports` is `none` or `code` |
//! | caption (`#+CAPTION`) | a table's `<caption>`; around a paragraph or src/example block, `<figure class="org-figure">` with `<figcaption>` |
//! | horizontal rule | `<hr>` |
//! | footnote reference | `<sup class="org-footnote-ref"><a id="fnr-N" href="#fn-N">N</a></sup>`; definitions in `<section class="org-footnotes">` as `<div class="org-footnote" id="fn-N">`, numbered in order of first reference; a reference with no definition in the exported document renders nothing, with a [`RenderDiagnostic::FootnoteUndefined`] |
//! | timestamp | `<time class="org-timestamp">` with its text |
//! | entity | its UTF-8 (`org-entities`) |
//! | subscript, superscript | `<sub>`, `<sup>` |
//! | line break | `<br>` |
//! | target, radio target | `<span class="org-target" id="t-N">` (empty), `<span class="org-radio-target" id="r-N">` text: N numbers them in order of first appearance, so no id spells a name (see [`encode_id`]'s module) |
//! | radio link | `<a class="org-radio" href="#r-…">`, or its text if the target is not rendered |
//! | statistics cookie | `<span class="org-cookie">` |
//! | LaTeX fragment, environment | `<code class="org-latex">`, `<pre class="org-latex-environment"><code>`: the source as text, never MathML |
//! | inline src block | `<code class="org-inline-src">` with its body (+ `language-L`) when its `:exports` is `code` or `both`; by Org's inline default (`results`) nothing. Its `{{{results(…)}}}` macro is removed unless `:exports` keeps results, and then (as any results macro babel keeps) replaced by its first argument before the page is parsed |
//! | macro | expanded as Org's export expands it, before anything is rendered (see **Macros** above); a macro left in the parse (in a property value, under a COMMENT headline) renders nothing |
//! | citation | `<span class="org-citation">`: the source as text; one holding an inline src block, babel call, export snippet, results macro or macro only its keys (fail closed) |
//! | `#+TRANSCLUDE:` | `<p class="org-transclusion">` holding a link to its member |
//! | property drawer | omitted unless [`RenderOptions::property_drawers`]: `<dl class="org-properties">`, one row per key with its value as [`Rendered::nodes`] reads it (`KEY` then every `KEY+` joined, `nil` none), plain text with only bracket links as links; always in [`Rendered::nodes`] as data |
//! | omitted (as Org's export omits them by default) | keywords, planning, clock, diary sexp, babel call, inline babel call, export snippets and blocks for other backends, comment, comment blocks |
//! | omitted (MAE's choice, unlike Org: see below) | every drawer but the property drawer (ADR-112 D2; Org's default exports all but `LOGBOOK`), `#+HTML:` and HTML export blocks and snippets (D3), affiliated keywords other than CAPTION (`#+ATTR_*` included) |
//! | omitted with a [`RenderDiagnostic`] | content past [`RENDER_MAX_DEPTH`], and text the parser left opaque (its nesting cap) or unplaced: unparsed text is never shown, as it may hold an unrendered region |

//!
//! Every deliberate difference from Org's own HTML export
//! (`org-html-export-as-html`) in what is shown, hidden or linked is listed,
//! with its reason and pinning test, in
//! `conformance/render-divergences.toml` (checked by
//! `tests/render_divergences.rs`).

mod anchors;
mod babel;
mod build;
mod cite;
mod expand;
mod hast;
mod html;
mod links;
mod meta;
mod notes;
mod objects;
mod prepared;
mod source;
mod structure;
mod text;
mod tree;

pub use anchors::{encode_id, heading_anchor, is_valid_id, slug, SLUG_MAX};
pub(crate) use hast::json_str;
pub use hast::to_hast;
pub use html::to_html;
pub use links::{is_valid_language, safe_external_url, safe_resolver_href};
pub use source::{
    node_source, normalise, replace_body, with_line_ending, BodyEditError, DECLARATION_KEYWORDS,
};
pub use text::{node_text, text, text_of};
pub use tree::{Attr, Element, Node, Tag, ATTRIBUTES, CLASSES, DATA_STATES, TAGS};

use crate::seeded::HashMap;
use crate::{Document, Semantics, Span};

/// Which anchors a headline gets besides the one every rendered headline's
/// heading carries, `h-` + [`slug`] of its title ([`heading_anchor`]),
/// which is where a KB link's `#fragment` lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum HeadlineIds {
    /// The section also carries the KB node's `:ID:` (`id-…`), else the
    /// `CUSTOM_ID` (`cid-…`), when there is one: links to the node or the
    /// custom id land there.
    #[default]
    Explicit,
    /// Only the heading's `h-` anchor; links to the node or custom id land
    /// on it.
    Slug,
}

/// What the caller decides about the output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RenderOptions {
    pub headline_ids: HeadlineIds,
    /// Render a description-less `http:`/`https:` link to an image
    /// (`.png`, `.jpg`, `.jpeg`, `.gif`, `.svg`, `.webp`, `.avif`) as
    /// `<img>`. Default off. A local image is never an image.
    pub images: bool,
    /// Render property drawers as `<dl class="org-properties">`. Default
    /// off, as in Org's export; [`Rendered::nodes`] carries them either way.
    pub property_drawers: bool,
    /// The HTML level a top-level headline renders at. See [`ToplevelHlevel`].
    pub toplevel_hlevel: ToplevelHlevel,
    /// How many headline levels render as headings; deeper ones render as
    /// list items. See [`HeadlineLevels`]. `None` (the default): every
    /// level is a heading.
    pub headline_levels: Option<HeadlineLevels>,
}

/// Org's `:headline-levels` (`#+OPTIONS: H:N`, `org-export-headline-levels`):
/// a headline whose RELATIVE level is above N renders as Org's export renders
/// a low-level headline (`org-export-low-level-p`), as a list item (see the
/// table above), and its sub-headlines with it.
///
/// The relative level is counted in stars, as `org-export-get-relative-level`
/// counts it: from the least level among the document's rendered top-level
/// headlines (`org-export--get-min-level`; an excluded or COMMENT one does
/// not count), which is relative level 1. A document whose headlines start
/// at `**` caps `***` under `H:1`. The HTML heading level
/// ([`ToplevelHlevel`]) plays no part: with `toplevel_hlevel` 2 and `H:2`,
/// `**` is an `<h3>` and `***` a list item, as in Org.
///
/// [`HeadlineLevels::from_level`] counts from a given level instead: Org's
/// export of a subtree, whose root is relative level 1.
///
/// mae-org does not read `#+OPTIONS:` (registered: `options-keyword`); a
/// host that exports as Org does reads `H:` there and passes it. Org's own
/// default is [`HeadlineLevels::ORG_DEFAULT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HeadlineLevels {
    levels: usize,
    from: Option<usize>,
}

impl HeadlineLevels {
    /// `org-export-headline-levels`' default.
    pub const ORG_DEFAULT: usize = 3;

    /// `levels` heading levels, counted from the document's top level.
    /// 0 makes every headline a list item, as `H:0` does in Org.
    pub fn new(levels: usize) -> Self {
        HeadlineLevels { levels, from: None }
    }

    /// The same number of levels counted from headlines of `level` stars
    /// (relative level 1; a shallower headline is a heading).
    pub fn from_level(self, level: usize) -> Self {
        HeadlineLevels {
            from: Some(level),
            ..self
        }
    }

    pub fn levels(self) -> usize {
        self.levels
    }

    /// Whether a headline of `level` stars renders as a list item, when the
    /// document's top level is `top`.
    pub(crate) fn caps(self, level: usize, top: usize) -> bool {
        let base = self.from.unwrap_or(top);
        // relative = level - base + 1 > levels, without underflow.
        level.saturating_add(1) > self.levels.saturating_add(base)
    }
}

/// The HTML heading level a top-level headline renders at: Org's
/// `org-html-toplevel-hlevel`. A headline with `n` stars renders as
/// `h{min(6, n + level - 1)}`. Only the tag changes: the `org-level-N` class,
/// the section structure and the anchors follow the stars, whatever the level.
///
/// The default is 1, MAE's behaviour so far. Org's ox-html defaults to 2,
/// because it renders `#+TITLE` as the page's `<h1>`; a host that renders the
/// title that way passes 2. Only 1 to 6 exist, so a level outside them cannot
/// be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToplevelHlevel(u8);

impl ToplevelHlevel {
    /// `Some` for 1 to 6, `None` otherwise.
    pub fn new(level: u8) -> Option<Self> {
        (1..=6).contains(&level).then_some(Self(level))
    }

    pub fn get(self) -> u8 {
        self.0
    }
}

impl Default for ToplevelHlevel {
    fn default() -> Self {
        Self(1)
    }
}

/// Where a KB link goes: caller-supplied data, never a callback (no
/// re-entrancy across WASM).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resolved {
    /// The link target. Validated with [`safe_resolver_href`]: a target
    /// it refuses leaves the link unresolved.
    pub href: String,
    /// The text of a link without a description.
    pub title: Option<String>,
    /// The target page's `CUSTOM_ID`s, each with the anchor it renders at
    /// ([`Rendered::custom_ids`] of that page). `[[id:X::#C]]` goes to
    /// `href#anchor` when `C` is here, and to `href` alone when it is not:
    /// never a placeholder, never a failure (ADR-119 D5).
    pub custom_ids: std::collections::BTreeMap<String, String>,
}

/// What the host found for an attachment or file link (ADR-115 D6,
/// Amendment 1 E3). Caller-supplied data, like [`Resolved`]: the host owns
/// its policy (which types it shows or offers, its size caps) and says what
/// came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttachmentState {
    /// The file can be shown or fetched: `<img src alt>` for an image link
    /// (`width` and `height` when known), `<a href>` for any other.
    Resolved(ResolvedAttachment),
    /// The name is not in the node's attachments, or its bytes are gone.
    Missing,
    /// The reader may not see it.
    Forbidden,
    /// Over the host's cap.
    TooLarge,
    /// Not a type the page displays or offers.
    Unsupported,
}

impl AttachmentState {
    /// The state's name, as `data-state` and the WASM JSON spell it:
    /// `resolved`, `missing`, `forbidden`, `too_large`, `unsupported`.
    pub fn as_str(&self) -> &'static str {
        match self {
            AttachmentState::Resolved(_) => "resolved",
            AttachmentState::Missing => "missing",
            AttachmentState::Forbidden => "forbidden",
            AttachmentState::TooLarge => "too_large",
            AttachmentState::Unsupported => "unsupported",
        }
    }
}

/// A file the page can show or link to ([`AttachmentState::Resolved`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedAttachment {
    /// The image's `src`, or the link's `href`. Validated as
    /// [`Resolved::href`] is, with [`safe_resolver_href`]: a URL it refuses
    /// leaves the link as if it were not in [`Resolver::attachments`].
    pub url: String,
    /// The file's media type (`image/png`, `application/pdf`), as the host
    /// determined it. Carried for the host; nothing is rendered from it.
    pub media_type: String,
    /// An image's intrinsic size in CSS pixels, so the page does not jump
    /// while it loads (D6). Rendered only on an `<img>`.
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// KB node id → [`Resolved`], an attachment or file link's target →
/// [`AttachmentState`], and the text of an unresolved link.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resolver {
    pub targets: HashMap<String, Resolved>,
    /// An attachment or file link's target exactly as the semantics expose
    /// it ([`crate::SemanticLink::target`]: `attachment:diagram.png`,
    /// `file:x.pdf`) → what the host found (ADR-115 E3). Only a link of
    /// Org's `attachment` type or `file` type (`file:`, `file+APP:`, or a
    /// file name such as `./x.png`) with no `::search` option, outside
    /// another link's description, is looked up. A
    /// [`AttachmentState::Resolved`] one renders `<img>` when it has no
    /// description and its name ends in an image extension of ox-html's
    /// `org-html-inline-image-rules` (`jpeg jpg png gif svg webp avif`, any
    /// case), and otherwise `<a class="org-link" href>` showing its
    /// description, or its NAME when it has none (Org's link to a file).
    /// Any other state renders the labelled placeholder
    /// `<span class="org-attachment" data-state="…">` showing the same. A
    /// target not here renders as any unresolved link. Independent of
    /// [`RenderOptions::images`], which is about `http(s)` images only: an
    /// entry here is the host's choice.
    pub attachments: HashMap<String, AttachmentState>,
    /// KB node id → the title it had, for a node in the KB's bin (ADR-125
    /// D6). An `id:` link that resolves nowhere else (not in
    /// [`Resolver::targets`], not on this page) and whose target is here
    /// renders `<span class="org-unresolved" data-state="deleted">` showing
    /// its description, or this title, or the placeholder when the title is
    /// empty (an E2E KB's). Only `id:` links are looked up: a fuzzy link is
    /// no node id. A target in `targets` too is live, never deleted.
    pub deleted: HashMap<String, String>,
    /// The text of a link that resolves nowhere and has no description.
    pub placeholder: String,
}

/// [`Resolver::placeholder`]'s default.
pub const DEFAULT_PLACEHOLDER: &str = "[?]";

impl Default for Resolver {
    fn default() -> Self {
        Resolver {
            targets: HashMap::default(),
            attachments: HashMap::default(),
            deleted: HashMap::default(),
            placeholder: DEFAULT_PLACEHOLDER.to_string(),
        }
    }
}

/// Content the renderer left out rather than guess at, or substituted.
/// Spans are in the SOURCE text (the text the document was parsed from),
/// whatever its macros expanded to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum RenderDiagnostic {
    /// Elements or objects nested deeper than [`RENDER_MAX_DEPTH`].
    TooDeep(Span),
    /// Text the parser left opaque (its nesting cap) or could not place.
    Unparsed(Span),
    /// The document's macros could not be expanded as Org's export expands
    /// them (at the macro the span covers): as Org's export produces no
    /// output then, the render is EMPTY (no body, no node metadata) and
    /// this is its only diagnostic but [`RenderDiagnostic::MacroEnvironment`].
    MacroFailed(MacroFailure, Span),
    /// A `{{{time(…)}}}` or `{{{modification-time(…)}}}` macro expanded
    /// with a fixed time (1970-01-01 00:00:00 UTC), or an
    /// `{{{input-file}}}` with nothing: Org reads the clock or the file
    /// there, and MAE's output depends on the text only (ADR-112 D4).
    MacroEnvironment(Span),
    /// A KB link's `#fragment` holds a macro and names a heading on another
    /// page, whose templates this render cannot know: the link goes to the
    /// node, without the fragment.
    FragmentMacro(Span),
    /// A footnote reference whose label has no definition in the exported
    /// document (its definition only in a COMMENT subtree or a comment,
    /// or nowhere): it renders nothing. The label is the source text at
    /// the span. Org's export stops there ("Definition not found for
    /// footnote"); MAE renders the rest, and a consumer can refuse it.
    FootnoteUndefined(Span),
    /// A KB link's `rel=`, `w=` or `c=` written with a value the link
    /// grammar refuses (a relation not `[a-z][a-z_-]{0,63}`, a weight or
    /// confidence that is no finite number): its `data-org-*` attribute is
    /// left out.
    LinkAttribute(Span),
    /// A property value whose macros cannot be expanded (as
    /// `{{{property(KEY)}}}` would expand them there): it is withheld,
    /// rendered as nothing in the node metadata and the drawer. The span
    /// is the property drawer's.
    PropertyWithheld(Span),
}

/// Why a document's macros could not be expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum MacroFailure {
    /// A macro with no template (`Undefined Org macro`, as in Org).
    Undefined,
    /// The same macro, with the same arguments, at the same place again
    /// (`Circular macro expansion`, as in Org).
    Circular,
    /// An `(eval …)` template: Org evaluates Lisp, MAE never does.
    Eval,
    /// A macro whose value MAE cannot know from the text: `property` with
    /// a search location or of a special property, `date` with a format,
    /// a `time` format outside the supported directives, `keyword` or
    /// `property` without a name, a counter past `u64`.
    Unsupported,
    /// The expansion would do more work, or grow larger, than a bound
    /// linear in the source allows (or nest deeper than it).
    Budget,
}

impl RenderDiagnostic {
    /// The name used in JSON.
    pub fn kind_name(&self) -> &'static str {
        match self {
            RenderDiagnostic::TooDeep(_) => "too_deep",
            RenderDiagnostic::Unparsed(_) => "unparsed",
            RenderDiagnostic::MacroFailed(f, _) => match f {
                MacroFailure::Undefined => "macro_undefined",
                MacroFailure::Circular => "macro_circular",
                MacroFailure::Eval => "macro_eval",
                MacroFailure::Unsupported => "macro_unsupported",
                MacroFailure::Budget => "macro_budget",
            },
            RenderDiagnostic::MacroEnvironment(_) => "macro_environment",
            RenderDiagnostic::FragmentMacro(_) => "fragment_macro",
            RenderDiagnostic::FootnoteUndefined(_) => "footnote_undefined",
            RenderDiagnostic::LinkAttribute(_) => "link_attribute",
            RenderDiagnostic::PropertyWithheld(_) => "property_withheld",
        }
    }

    pub fn span(&self) -> Span {
        match self {
            RenderDiagnostic::TooDeep(s)
            | RenderDiagnostic::Unparsed(s)
            | RenderDiagnostic::MacroFailed(_, s)
            | RenderDiagnostic::MacroEnvironment(s)
            | RenderDiagnostic::FragmentMacro(s)
            | RenderDiagnostic::FootnoteUndefined(s)
            | RenderDiagnostic::LinkAttribute(s)
            | RenderDiagnostic::PropertyWithheld(s) => *s,
        }
    }

    /// The same diagnostic at span `s`.
    pub(crate) fn at(self, s: Span) -> RenderDiagnostic {
        match self {
            RenderDiagnostic::TooDeep(_) => RenderDiagnostic::TooDeep(s),
            RenderDiagnostic::Unparsed(_) => RenderDiagnostic::Unparsed(s),
            RenderDiagnostic::MacroFailed(f, _) => RenderDiagnostic::MacroFailed(f, s),
            RenderDiagnostic::MacroEnvironment(_) => RenderDiagnostic::MacroEnvironment(s),
            RenderDiagnostic::FragmentMacro(_) => RenderDiagnostic::FragmentMacro(s),
            RenderDiagnostic::FootnoteUndefined(_) => RenderDiagnostic::FootnoteUndefined(s),
            RenderDiagnostic::LinkAttribute(_) => RenderDiagnostic::LinkAttribute(s),
            RenderDiagnostic::PropertyWithheld(_) => RenderDiagnostic::PropertyWithheld(s),
        }
    }
}

/// How deep the renderer descends (elements and objects together); deeper
/// content is omitted with a [`RenderDiagnostic::TooDeep`]. Bounds the
/// renderer's recursion, so a hostile document cannot exhaust a stack.
pub const RENDER_MAX_DEPTH: usize = 256;

/// A KB node's rendered metadata: titles and aliases through the same inline
/// path as the body (inline elements only: no block element, no id, no
/// footnote, and no same-page link, since it may be shown on another page).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NodeMeta {
    pub id: String,
    /// The node's anchor id on this page; `None` for the file node.
    pub anchor: Option<String>,
    pub title: Vec<Node>,
    /// The title with every link replaced by what it shows (its
    /// description, else its resolved title or the placeholder), and no
    /// `<a>` anywhere: for a consumer that wraps the title in its own link,
    /// which must not hold another (an HTML parser would split them).
    pub title_unlinked: Vec<Node>,
    pub aliases: Vec<Vec<Node>>,
    /// The node's properties (canonical keys, as [`crate::SemanticNode`]),
    /// each value plain text in which only bracket links are links.
    pub properties: Vec<(String, Vec<Node>)>,
}

/// A rendered document.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Rendered {
    /// The page body: the children of the hast root.
    pub body: Vec<Node>,
    /// One per KB node the page EXPORTS, in [`Semantics::nodes`] order: a
    /// node in a COMMENT or `:noexport:` subtree (as written, or as its
    /// macros expanded) has none, and a headline a macro made is never
    /// one. What to publish is these, not [`Semantics::nodes`].
    pub nodes: Vec<NodeMeta>,
    /// Sorted by span, then kind.
    pub diagnostics: Vec<RenderDiagnostic>,
    /// Each `CUSTOM_ID` of a headline the page renders, with the anchor its
    /// section landed on, sorted by `CUSTOM_ID`. Not always `cid-…`: a
    /// headline that is also a KB node is anchored at its `id-…`. What a
    /// resolver gives another page's `[[id:X::#CUSTOM_ID]]` (see
    /// [`Resolved::custom_ids`]).
    pub custom_ids: Vec<(String, String)>,
}

/// Which serialisation [`Rendered::to_json`] embeds trees as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TreeFormat {
    /// Each tree as a hast root object.
    Hast,
    /// Each tree as an HTML string.
    Html,
}

/// Renders `doc` (whose semantics are `sem`): its macros expanded as
/// Org's export expands them, then the expanded text parsed and rendered
/// (see `expand`). When they cannot be, the render is empty but for a
/// [`RenderDiagnostic::MacroFailed`].
pub fn render(
    doc: &Document,
    sem: &Semantics,
    options: &RenderOptions,
    resolver: &Resolver,
) -> Rendered {
    let p = prepared::prepare(doc, sem);
    let mut diagnostics = p.notes.clone();
    let (body, nodes, custom_ids) = match p.failed {
        Some(f) => {
            diagnostics.push(f);
            (Vec::new(), Vec::new(), Vec::new())
        }
        None => {
            // One reading of the document for the page and its nodes.
            let cx = p.cx();
            let page = build::page_with(
                &p.doc,
                cx.clone(),
                options,
                resolver,
                build::Mode::Page,
                None,
            );
            let (nodes, notes) = meta::nodes(&p, cx, sem, options, resolver, &page.table);
            let unseen = notes::unrendered_undefined(&p.doc, &p.sem);
            let found = page.diagnostics.into_iter().chain(notes).chain(unseen);
            diagnostics.extend(found.map(|d| p.to_source(d)));
            let mut custom: Vec<_> = page.table.custom_ids.into_iter().collect();
            custom.sort();
            (page.body, nodes, custom)
        }
    };
    diagnostics.sort();
    diagnostics.dedup();
    Rendered {
        body,
        nodes,
        diagnostics,
        custom_ids,
    }
}

/// The body of [`render`] as HTML.
pub fn render_html(
    doc: &Document,
    sem: &Semantics,
    options: &RenderOptions,
    resolver: &Resolver,
) -> String {
    to_html(&render(doc, sem, options, resolver).body)
}

/// The body of [`render`] as a hast root (JSON).
pub fn render_hast(
    doc: &Document,
    sem: &Semantics,
    options: &RenderOptions,
    resolver: &Resolver,
) -> String {
    to_hast(&render(doc, sem, options, resolver).body)
}

/// Text rendered inline-only, as [`NodeMeta::title`] is: `text` parsed as
/// Org objects (a title, an alias, any secondary string).
pub fn render_inline(text: &str, options: &RenderOptions, resolver: &Resolver) -> Vec<Node> {
    meta::inline(text, options, resolver)
}

impl Rendered {
    /// The whole result as JSON: `{"body": T, "nodes": [{"id", "anchor",
    /// "title": T, "title_unlinked": T, "aliases": [T], "properties":
    /// [{"key", "value": T}]}],
    /// "diagnostics": [{"kind", "start", "end"}], "custom_ids":
    /// [{"custom_id", "anchor"}]}`, each tree `T` in `format`.
    pub fn to_json(&self, format: TreeFormat) -> String {
        hast::rendered_json(self, format)
    }
}
