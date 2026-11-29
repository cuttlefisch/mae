//! Typed views over the tree. Each is a thin wrapper over a node; everything
//! it returns is read from the node's tokens, so a view can never disagree
//! with the text.

use crate::kind::SyntaxKind::{self, *};
use crate::kind::{SyntaxNode, SyntaxToken};

mod link;
pub use link::{Link, LinkAbbrevs, LinkFormat, LinkInfo};
mod table;
pub use table::{Table, TableCell, TableRow, ROW_MARKS};

fn token(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == kind)
}

fn span_of_token(t: &SyntaxToken) -> crate::Span {
    let r = t.text_range();
    crate::Span::new(r.start().into(), r.end().into())
}

fn child(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
    node.children().find(|c| c.kind() == kind)
}

macro_rules! view {
    ($(#[$doc:meta])* $name:ident, $($kind:pat_param)|+) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(SyntaxNode);

        impl $name {
            /// The view of `node`, if it is of this kind.
            pub fn cast(node: SyntaxNode) -> Option<Self> {
                matches!(node.kind(), $($kind)|+).then(|| Self(node))
            }

            /// The underlying node.
            pub fn syntax(&self) -> &SyntaxNode {
                &self.0
            }
        }
    };
}

view!(
    /// A headline and its subtree.
    Headline,
    HEADLINE
);
view!(
    /// A `:PROPERTIES:` drawer in a position Org reads properties from.
    PropertyDrawer,
    PROPERTY_DRAWER
);
view!(
    /// Any `#+begin_X`…`#+end_X` block, or a dynamic block.
    Block,
    CENTER_BLOCK | QUOTE_BLOCK | SPECIAL_BLOCK | SRC_BLOCK | EXAMPLE_BLOCK | EXPORT_BLOCK | COMMENT_BLOCK | VERSE_BLOCK | DYNAMIC_BLOCK
);
view!(
    /// A `#+KEY: value` keyword element.
    Keyword,
    KEYWORD
);

impl Headline {
    /// The number of stars: Org's `:true-level`, which decides structure.
    /// Under `#+STARTUP: odd` Org also reports a reduced `:level`
    /// (`(stars + 1) / 2`); that view setting is not modelled in O1.
    pub fn level(&self) -> usize {
        token(&self.0, STARS).map_or(0, |t| t.text().len())
    }

    /// The TODO keyword, if the headline has one from the active sequences.
    pub fn todo(&self) -> Option<String> {
        token(&self.0, TODO_KEYWORD).map(|t| t.text().to_string())
    }

    /// The priority character of a `[#X]` cookie.
    pub fn priority(&self) -> Option<char> {
        token(&self.0, PRIORITY).and_then(|t| t.text().chars().nth(2))
    }

    /// Whether the headline is marked `COMMENT`.
    pub fn is_commented(&self) -> bool {
        token(&self.0, COMMENT_MARKER).is_some()
    }

    /// The title as written (its objects' text, markup included).
    pub fn title(&self) -> String {
        // `:raw-value` is `org-trim`med; the title node keeps a content CR.
        child(&self.0, HEADLINE_TITLE).map_or_else(String::new, |t| {
            t.to_string().trim_matches(crate::text::is_trim).to_string()
        })
    }

    /// The tags, in order, as written. Like `org-split-string` on `:`, an
    /// empty tag between two colons is kept (`:x::y:` → `x`, ``, `y`).
    pub fn tags(&self) -> Vec<String> {
        let Some(t) = token(&self.0, TAGS) else {
            return Vec::new();
        };
        let inner = t
            .text()
            .strip_prefix(':')
            .and_then(|t| t.strip_suffix(':'))
            .unwrap_or("");
        inner.split(':').map(str::to_string).collect()
    }

    /// The section directly under the headline (before any sub-headline).
    pub fn section(&self) -> Option<SyntaxNode> {
        child(&self.0, SECTION)
    }

    /// The property drawer Org reads this headline's properties from.
    pub fn property_drawer(&self) -> Option<PropertyDrawer> {
        self.section()
            .and_then(|s| child(&s, PROPERTY_DRAWER))
            .and_then(PropertyDrawer::cast)
    }

    /// Direct sub-headlines.
    pub fn children(&self) -> impl Iterator<Item = Headline> {
        self.0.children().filter_map(Headline::cast)
    }
}

/// One `:KEY: value` line of a property drawer. Read, never built outside
/// this crate (`#[non_exhaustive]`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Property {
    /// The key in canonical form: Org property keys are case-insensitive,
    /// so keys that Emacs's case folding equates are equal here (ASCII shown
    /// upper case). An appending key keeps its `+` (`MULTI+`).
    pub key: String,
    /// The value, trimmed.
    pub value: String,
    /// The value's UTF-8 byte span in the source, half-open: its `VALUE`
    /// token. An empty value is the zero-length span just after the key's
    /// closing colon.
    pub value_span: crate::Span,
    /// The `NODE_PROPERTY` node; the key as written is its `NAME` token.
    pub node: SyntaxNode,
}

impl Property {
    /// The key exactly as written in the file.
    pub fn key_as_written(&self) -> String {
        token(&self.node, NAME).map_or_else(String::new, |t| t.text().to_string())
    }

    /// Whether the key ends in `+` (`:KEY+:`, which appends in Org).
    pub fn is_append(&self) -> bool {
        self.key.ends_with('+') && self.key.len() > 1
    }
}

/// The headlines under `root`, in document order. A headline is a child
/// of the document or of a headline, so only those are descended into:
/// the walk passes over sections, their elements and every object.
pub(crate) fn headline_nodes(root: &SyntaxNode) -> Vec<SyntaxNode> {
    let mut out = Vec::new();
    let mut walk = root.preorder();
    while let Some(ev) = walk.next() {
        let rowan::WalkEvent::Enter(n) = ev else {
            continue;
        };
        match n.kind() {
            HEADLINE => out.push(n),
            _ if n == *root => {}
            _ => walk.skip_subtree(),
        }
    }
    out
}

/// Two property keys are the same key iff Emacs's case folding says so.
/// Folding maps ASCII letters to lower case and never maps anything else to
/// ASCII (checked when the tables are generated), so upper-casing the ASCII
/// afterwards keeps that equivalence and reads naturally (`ID`, `CUSTOM_ID`).
pub(crate) fn canonical_key(written: &str) -> String {
    crate::chars::fold(written).to_ascii_uppercase()
}

impl PropertyDrawer {
    /// The properties, in file order.
    pub fn properties(&self) -> Vec<Property> {
        self.0
            .children()
            .filter(|n| n.kind() == NODE_PROPERTY)
            .filter_map(|node| {
                let key = canonical_key(token(&node, NAME)?.text());
                let value_token = token(&node, VALUE);
                let value = value_token
                    .as_ref()
                    .map_or_else(String::new, |t| t.text().to_string());
                let value_span = match &value_token {
                    Some(t) => span_of_token(t),
                    None => {
                        let at = node
                            .children_with_tokens()
                            .filter_map(|e| e.into_token())
                            .filter(|t| t.kind() == COLON)
                            .last()
                            .map_or(node.text_range().start(), |t| t.text_range().end());
                        crate::Span::new(at.into(), at.into())
                    }
                };
                Some(Property {
                    key,
                    value,
                    value_span,
                    node,
                })
            })
            .collect()
    }

    /// The value of `key` (any case). The last occurrence wins, as in Org.
    pub fn get(&self, key: &str) -> Option<String> {
        let want = canonical_key(key);
        self.properties()
            .into_iter()
            .rev()
            .find(|p| p.key == want)
            .map(|p| p.value)
    }
}

impl Block {
    /// The block's kind (`SRC_BLOCK`, `SPECIAL_BLOCK`, …).
    pub fn kind(&self) -> SyntaxKind {
        self.0.kind()
    }

    fn begin_line(&self) -> Option<SyntaxNode> {
        child(&self.0, BLOCK_BEGIN)
    }

    /// The name as written: `src` in `#+begin_src`, `foo` in `#+BEGIN: foo`.
    pub fn name(&self) -> String {
        self.begin_line()
            .and_then(|l| token(&l, BLOCK_NAME))
            .map_or_else(String::new, |t| t.text().to_string())
    }

    /// Everything after the name on the opening line, trimmed; `None` if empty.
    pub fn parameters(&self) -> Option<String> {
        self.begin_line()
            .and_then(|l| token(&l, PARAMETERS))
            .map(|t| t.text().to_string())
    }

    /// The raw contents of a lesser block (src, example, export, comment,
    /// verse). `None` for blocks whose contents are elements, or empty ones.
    pub fn raw_contents(&self) -> Option<String> {
        token(&self.0, BLOCK_CONTENT).map(|t| t.text().to_string())
    }
}

impl Keyword {
    /// The key as written, without `#+` and `:`.
    pub fn key(&self) -> String {
        token(&self.0, KEY).map_or_else(String::new, |t| t.text().to_string())
    }

    /// The value, trimmed.
    pub fn value(&self) -> String {
        token(&self.0, VALUE).map_or_else(String::new, |t| t.text().to_string())
    }
}
