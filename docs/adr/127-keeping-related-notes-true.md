# ADR-127: Keeping related notes true when one changes

**Status:** Proposed (design), 2026-12-25. Phased M1–M8 (below). M1 is built: the claim hash and
the state hash (D1, D2), and `impact`, the two hashes and the suggestion queue as read-only Scheme
primitives and MCP tools (D8). M2 onwards is design only.
**Extends:** ADR-121 (KB types): a property schema gains a `claim` column and a kind a `:STATE:`
(D2, built); a relation declaration gains `:PROPAGATES:` (with `on state`), `:SECTION:` and
`:TRACE:` (D4, D5, M2).
**Relates to:** ADR-029 (the CRDT is truth), ADR-030 (the inline link grammar), ADR-092 (one
write path), ADR-093 (the node CRDT carries properties), ADR-101 (structured edges and their
review), ADR-106 and ADR-116 (version history), ADR-048 (AI residency), ADR-086 (an empty answer
is not a failure).
**Evidence:** measured on a private corpus of about 4,500 notes and 1,200 commits. The figures
below are cited only that way. The generic fixture KB is in
`docs/verification/fixtures/propagation/`, and the claim hash's vectors are in
`docs/verification/fixtures/claim-hash/vectors.json`.

## Context

A note is often written against another one: a procedure against the decision it applies, a
summary against its sources. When the decision changes, the procedure goes on saying what the old
decision said. Nothing in MAE notices. The pieces that could notice are there and unused:

- ADR-121's typed traversal has an `impact` (the bounded reverse closure over named relations),
  with no surface that returns it to a script;
- the daemon keeps a suggestion queue (`hygiene_suggestions`) that only its own JSON-RPC lists;
- the version hash (`NodeVersion::compute_hash_v2`) covers every property, so it moves when an
  access stamp is written, and `updated_at` moves on every write. Neither can say "this note's
  content changed since I last looked".

The behaviour wanted: when a note changes, the engine knows which notes were written against its
earlier content, says so on those notes until someone (a person or an agent) has looked, and
re-derives by itself whatever is mechanically derived. It does this from stored state, so it is
still right after the editor was closed, the watcher was paused or a peer synced a week of edits at
once. Events only make it prompt.

Five rules shape the design, each with its source:

| # | Rule | Source |
|---|---|---|
| R1 | **Staleness is a query, not an event.** Each dependency stores the hash of the target it was last checked against (a verifying trace); stale means the target's hash differs now. | Mokhov, Mitchell and Peyton Jones, "Build Systems à la Carte" (verifying traces); the suspect links of requirements tools |
| R2 | **Early cutoff.** A review that ends in "still true" updates the trace and nothing else, so nothing further becomes stale. Only an edit of the dependent makes its own dependents stale. | The same paper (early cutoff); Salsa's backdating |
| R3 | **Only declared dependencies propagate.** A plain mention is not a dependency; the KB's type says which relations propagate. | de Kleer, "An Assumption-based TMS" (a TMS acts only along recorded justifications). Measured: the share of marks that pointed at a real change ranged from 2 % to 97 % by relation. |
| R4 | **A second mechanism looks for what nobody declared**, and only suggests. | Measured: links alone found 7 % to 17 % of the notes that changed together. |
| R5 | **Rules are measured and can go quiet.** | Wikidata's property-constraint history; alert fatigue |

Marking every backlink was measured too: about 420 marks a day at a lift of 1.16 over chance, a
flood. And the engine never rewrites prose by itself or marks a note "verified" because a model
said so: a detector proposes, a reader decides.

## Decision

### D1. The claim hash: what a reader relies on, and nothing that moves on its own; the state apart

`claim_hash(node)` hashes the node's **title, tags, the properties its KB type declares
claim-bearing (D2), and its text (body, then continuation)**. It leaves out the item's state (the
todo state, and the property its kind names as its `:STATE:`, D2), which `state_hash(node)` covers
on its own; every other property (access stamps, the review trace, counters, the activity hash);
the priority, the kind, the aliases, the source and every timestamp.

**Why the state is apart.** Measured on the private corpus (59 dependents that a citation-based list
raised and a reader then judged one by one): of 24 raised only because the target's status word had
moved (a task started, a question asked or answered), none needed an edit; of 35 raised because the
target's text had changed, 9 did. So a dependent compares against the claim hash, and only a
relation declared `on state` (D4: a schedule that waits on a task, not prose that cites it) compares
against the state hash too. It is computed over the node **as the store holds it**
(the projection, ADR-029), so a file-backed KB and a native KB holding the same node give the same
hash, and an outside implementation reproduces it from the fields alone.

**The definition, normative.** `mae-claim/1`, prefix `c1:`:

```
claim_hash = "c1:" ‖ lowercase-hex(SHA-256(payload))[0..32]

payload    = ns("mae-claim/1") ‖ ns(TITLE) ‖ ns(TAGS) ‖ ns(PROPS) ‖ ns(TEXT)
ns(b)      = ASCII-decimal(len(b)) ‖ ":" ‖ b ‖ ","          (a netstring; len in bytes)
TAGS       = ns(t1) ‖ ns(t2) ‖ …   for the tags, normalised, empty ones dropped, duplicates
             (after normalising) dropped, sorted by their UTF-8 bytes (= by code point; never by
             UTF-16 code unit)
PROPS      = ns(k1) ‖ ns(v1) ‖ ns(k2) ‖ ns(v2) ‖ …   for the claim properties, duplicate pairs
             (after normalising) dropped, sorted by key, then by value, each compared by its
             UTF-8 bytes (never by the framed bytes: "aa" comes before "b")
```

Every string is UTF-8. The fields:

- **lf(s)**: every `CR LF` becomes `LF`, then every remaining `CR` becomes `LF`.
- **trim(s)**: remove leading and trailing characters that are TAB (U+0009), LF (U+000A), CR
  (U+000D) or SPACE (U+0020). Only these four: "whitespace" differs between languages (Python's
  `str.strip()` also strips U+001C–U+001F, Rust's `trim` does not).
  No other character is trimmed anywhere: not FORM FEED, not U+001C–U+001F, not NO-BREAK SPACE.
- **TITLE** = trim(lf(title)).
- **A tag** = trim(lf(tag)).
- **A claim property** is a pair (k, v) of the node's properties with k = ascii-lowercase(trim(key))
  and v = trim(lf(value)), kept when v is not empty, k is one of the kind's claim keys (D2, compared
  in ASCII lower case), k is not the kind's state key (D2), and k is not one of the keys that can
  never be a claim: `id`, `custom_id`, `kind`, `aliases`, `link-checked`, `last-accessed`, `hash`.
  The key is trimmed before it is compared; a value's line ends go through lf, so a `CR LF` inside
  a value is one LF. The comparison lowers ASCII letters only, while the stored key is already
  case-folded beyond ASCII (`properties`, below), so a claim key with a non-ASCII letter is
  declared in lower case (vector `non-ascii-claim-key`).
- **The rule is per kind.** Which keys are claims and which is the state is what the NODE's kind
  declares (D2): a property named like another kind's state key is a claim on a node whose kind
  declares it `claim: yes`.
- **TEXT**, in this order: (1) start from the body; (2) if the continuation is not empty, append
  it, first adding one LF only when the body is not empty and does not already end in LF (this is
  exactly how `CozoKbStore::fold_continuations` folds it, so detach never moves a hash; a body
  ending in LF gets none); (3) apply lf, so a lone CR anywhere is a line break; (4) split on LF;
  (5) remove trailing TAB and SPACE, and only those, from every line, keeping its leading blanks
  (indentation is content); (6) then drop the empty lines at the start and at the end, so a line
  of blanks at an edge goes too; (7) join with LF. Empty lines inside are kept, and so is their
  number: in Org two blank lines end a list.
- **No Unicode normalisation.** `é` written as U+00E9 and as U+0065 U+0301 give different hashes.
  The hash is a claim about the bytes a reader sees, and NFC would tie it to each implementation's
  Unicode tables (two versions disagree on characters one of them does not have yet; `mae-names`
  pins its Unicode crates exactly for this reason). MAE never re-normalises stored text.

**The state hash, normative.** `mae-state/1`, prefix `s1:`, the same `ns`, lf and trim:

```
state_hash    = "s1:" ‖ lowercase-hex(SHA-256(state_payload))[0..32]
state_payload = ns("mae-state/1") ‖ ns(TODO) ‖ ns(STATE)
TODO          = trim(lf(todo state)), or empty when there is none
STATE         = ns(s) ‖ ns(v) for each distinct non-empty v = trim(lf(value)) of a property whose
                ascii-lowercase(trim(key)) is s, the kind's state key, distinct after trimming
                (`open` and `open ` are one value), sorted by UTF-8 bytes; empty when the kind
                names no state key or the node holds no such value
```

A node of a kind with no `:STATE:` has a state hash over its todo state alone; one with neither has
the hash of an empty state, the same for every such node.

**How the org text maps to the fields.** The projection is ADR-112's (`org_ingest`); this section
states what of it an implementation needs to reproduce the hashed fields from org text.

- A node's property drawer is not in its body (the drawer is its properties, as written: links in
  its values are not rewritten). A heading node's title is its heading text without stars, todo
  keyword, priority and tags; the keyword is its todo state. (A heading marked `COMMENT` is no
  node, so no title holds that marker.)
- **A title is plain text** (a heading's, a `#+title`, a list item's): a link reads as its
  description (else the store form's, else its path); the marks of all six kinds of emphasis,
  `*bold*`, `/italic/`, `_underline_`, `+strike+`, `=verbatim=` and `~code~`, are dropped and their
  contents kept; everything else (an entity, a macro, a timestamp, `x^2`) stays as written; then
  the title's blanks are collapsed and trimmed. This is what a reader of
  the rendered note reads, so adding emphasis to a title moves no hash.
  **A title's blanks are exactly SPACE, TAB, LF, FF and CR**: every run of them, however mixed, is
  one space, and none is left at either end. Every other character stays as written, U+00A0 and the
  other Unicode spaces included: this set is narrower than the one that bounds `=verbatim=` in D1a
  (vectors `title-blanks-tab-and-form-feed`, `title-blanks-no-break-space-kept`,
  `title-blanks-mixed-run`).
- **A link in a title with no description** reads as its PATH as Org reads it (D1a: a line break
  with the blanks around it is one space, backslashes halved), whole: `id:`, a `::search` and a
  `?query` stay (`[[id:x]]` reads `id:x`), a `#+LINK:` abbreviation is not expanded (`[[ex:foo]]`
  reads `ex:foo`), and an angle link's PATH is without its `<` and `>`. A description of blanks
  is none. The store form's description (after `|`) is a KB link's only, and only a non-empty
  one: `[[x|y]]` reads `y`, `[[x|]]` reads `x|`. (Vectors `title-link-paths`,
  `title-link-without-description`.)
- **A file node's title** is the value of **every `#+title:` keyword in the file** (any letter
  case), each trimmed, joined by one space, the whole trimmed, then read as plain text (which makes each run of blanks one space): one under
  a heading, in a quote or center block, in a drawer or in a `COMMENT` subtree counts too (vectors
  `title-keyword-in-quote-and-center-blocks`, `title-keyword-in-a-drawer`,
  `title-keyword-in-a-comment-subtree`). A line
  inside a `src`, `example`, `comment`, `export` or `verse` block is that block's content and no
  keyword (vectors `title-every-keyword`, `title-sample-in-a-src-block`,
  `title-sample-in-an-export-block`, `title-sample-in-a-comment-block`). As Org reads a keyword
  line, the key runs to the last colon of the word after `#+`, so `#+title:x: y` is another
  keyword. This is `org-collect-keywords`'s reading (Org 9.7.11; Org's export and org-roam use
  it), which ADR-112 D5's org-element rule gives. `org-get-title` is a regexp scan that also
  counts lines inside blocks; MAE followed it until this decision, so a sample `#+title:` in a
  src block renamed its note.
- **Without a title** (no `#+title:`, or only empty ones) a file node's title is its id; a heading
  node without heading text has the empty title (vectors `title-absent`, `title-empty`,
  `title-empty-heading`).
- **File keywords.** `#+filetags:`, `#+todo_state:` and `#+kind:` count in the zeroth section
  (before the first heading) only. `#+filetags:` lines accumulate, each split on blanks and `:`,
  a tag kept once. Of `#+todo_state:` and of `#+kind:` the last line wins, and an empty last value
  leaves none. A `#+kind:` line replaces the drawer's `:KIND:`, an empty one too (the node is then
  a `note`). The todo state is the node's `#+todo_state:`, none without one (vectors
  `file-keywords`, `file-keywords-empty-last`).
- **Todo keywords** of a heading are those of the file's own `#+TODO:`, `#+SEQ_TODO:` and
  `#+TYP_TODO:` lines when it has any, even only empty ones (then no heading has a keyword), and
  otherwise the fixed set `TODO`, `NEXT`, `WAIT`, `DONE`,
  `CANCELLED`, `DEFERRED` (case-sensitive); a KB's declared vocabulary plays no part. A keyword
  is followed by a space or the end of the line; in a `#+TODO:` line a `(…)` suffix (`OPEN(o)`) is
  not part of the word, `|` separates open from done states, and an empty line declares no keywords.
- **A heading node's tags** are the file's `#+filetags` and the heading's own tags, each once, never
  those of the headings above it; **this is intended to count in its claim hash.** The tags are the
  ones the store holds and a reader finds the heading by (Org's file tags apply to every heading),
  and the store keeps no record of which came from the file: a native KB has no file to inherit
  from, so leaving inherited tags out would give one node two hashes, one before and one after its
  KB stops reading files. The cost, accepted: editing `#+filetags` moves the claim hash of every
  heading and list item node of that file, so their dependents are marked.
- **`properties`** are the node's drawer lines, keys case-folded to lower case, non-ASCII letters
  too, one character to one character, as Emacs's `case-fold-search` folds them (`:NÚMERO:` is
  `número`). A repeated key keeps its last value, then every `KEY+` value in order, joined by one
  space; a value of exactly `nil` is no value, and a key left with none is absent (vector
  `property-key-reading`). So a `nil` written after a value removes it, and `KEY+` values still
  count (`property-nil-last`). Of two `:ID:` lines in a drawer the last names the node
  (`two-id-lines`). A key written with no value is kept, with the empty value (it is no
  claim and no state: both need a non-empty value; vector `property-empty-value`). **The node's
  own `ID` is never among them.** A file
  node's `KIND` and `ALIASES` are not either (they are fields, not properties); a heading or list
  item node keeps `kind` and `aliases` among its properties as well. Neither is ever a claim (D1's
  never-claim list).
- **A property drawer is one only where Org reads it:** under a heading and its planning line, at
  the start of the file, or as a list item's (above). A `:PROPERTIES:` drawer anywhere else is a
  drawer like any other: no property, no node and no link of its own (vector
  `link-misplaced-property-drawer`).
- **Blanks outside titles.** For making a line blank and for trimming a line's end or a property
  value, FORM FEED and U+00A0 are text: a line is blank, and its end trimmed, by SPACE and TAB only
  (vectors `blanks-outside-titles`, `link-verbatim-over-a-no-break-space-line`). The bounds of a
  mark (D1a) have their own, wider set.
- **The body of a file node** starts after its *leading block* and runs to the first node nested in
  it (a heading or list item with an `:ID:`), or to the end. The leading block is the run, from the
  start of the file, of comment lines, the property drawer, `#+KEY: value` keyword lines, and the
  blank lines among them. It ends at the first other element: text, a heading, a table, a list,
  any `#+begin_…` block (a comment block included), a `#+BEGIN:` dynamic block, or a `#+call:`
  line, which is a babel call and no keyword (vector `call-ends-the-leading-block`).
- **Affiliated keywords** are Org's: `#+caption:`, `#+data:`, `#+header:`, `#+headers:`,
  `#+label:`, `#+name:`, `#+plot:`, `#+resname:`, `#+result:`, `#+results:`, `#+source:`,
  `#+srcname:`, `#+tblname:` and `#+attr_…:`, in any letter case; with an element right under them
  (no blank line, comment or heading between) they are part of that element, so of the body, and
  otherwise they are plain keywords.
- **A comment line** is `#` alone or `#` and a space, after optional blanks. It is **not body in a
  file node's leading block, and body everywhere else**: after the first other element of a file
  node, in a heading node (also directly under its drawer), in a list item node, in a continuation.
  `#word` is not a comment line, and a `#+begin_comment` block is always text.
- **A list item is a node** when it has a property drawer of its own holding an `:ID:`: a drawer
  named `PROPERTIES`, the item's first element or the one after its first paragraph, whose
  non-blank lines are all `:KEY: value`. Its title is its tag, ` :: ` and the text of its first
  paragraph before the drawer when it has a tag and that text; whichever of the two it has when it
  has only one; the id when it has neither. So `- desk ::` with nothing before its drawer has the
  title `desk` (vector `list-item-tag-without-text`). Its tags are the file's `#+filetags`; its
  properties are its drawer's; it has no todo state.
- **What a list item's title leaves out**, as Org's item syntax reads the line, after the bullet
  and in this order: a counter cookie (`[@3]`, `[@start:3]`, `[@a]`: digits or one ASCII letter),
  whether or not blanks follow it; then a checkbox (`[ ]`, `[X]`, `[x]` or `[-]`) followed by a
  space, a tab or the line's end. Both are optional and neither is title text: `- [@3] [ ] x`
  has the title `x`. What does not fit that order or form is title text (`[ ] [@3] x` has the
  title `[@3] x`; `[y] x` and `[ ]x` stay whole). Only an unordered item (`-`, `+`, `*`) has a
  tag: in an ordered one (`1.`, `1)`) `TAG :: ` is part of the text as written. (Vectors
  `list-item-checkbox…`, `list-item-counter…`.)
- **The body of a heading node** starts after its heading line, planning line and property drawer;
  a list item node's after its drawer. Both stop at the first node nested in them; what follows the
  nested nodes is the continuation. A type note (`:KIND: kb-type`) is one node: everything after its
  leading block is its body.
- **Nested nodes and the continuation.** A heading or a list item that is a node ends the body of
  whatever holds it, at its first line. The holder's continuation is every stretch of its element
  after that point that no nested node covers, concatenated in order, each in store form: for a list
  with item nodes among plain items, the plain items between and after them, then what follows the
  list. A list item node covers its own line and its indented text.
- **A node's text is its own:** a heading node inside a file is its own node with its own hash, and
  a change in it does not move the file node's hash (the test
  `a_heading_node_edit_moves_its_own_hash_not_its_file_nodes`).
- **A `:noexport:` subtree is text like any other.** Its bytes are in the enclosing node's body or
  continuation, so they are in the claim hash (and in search). ADR-112 D2 decides that an
  excluded-tag or `COMMENT` subtree contributes **no node and no link**: a heading in it with an
  `:ID:` is not a node, and its links give no edge and are kept as written (D1a). So `impact` does
  not follow them, although the note's claim hash moves with them. The same holds for the other
  content Org does not export (D1a lists it: an `:ARCHIVE:` heading's contents, unselected
  content under `#+SELECT_TAGS:`): it is text and hashed, but no node is read in it. The stored edges are derived
  from the stored body and continuation read alone, so what excludes a subtree there is a
  `:noexport:` (or `COMMENT`) on a heading inside that text.
- Links are kept in store form (D1a).

#### D1a. The store form of links (normative)

The stored body and continuation are the file's own bytes with some links rewritten; nothing else
changes.

**Which links.** A bracket link, `[[PATH]]` or `[[PATH][DESCRIPTION]]`, as Org reads one: PATH holds
no unescaped `[` or `]`. Everything else is kept byte for byte: plain and angle links, and any
bracket link in the places below. **A bracket pair that is part of a plain link is no bracket
link.** **The registered link types** are `id`, `eww`, `rmail`, `mhe`, `irc`, `info`, `gnus`,
`docview`, `bibtex`, `bbdb`, `w3m`, `doi`, `file+sys`, `file+emacs`, `shell`, `news`, `mailto`,
`https`, `http`, `ftp`, `help`, `file` and `elisp`, in any letter case (what `emacs -Q` registers
with Org 9.7.11; a `#+LINK:` line adds none). They decide plain and angle links only, and are not
the closed list of PATH schemes below. Org's plain link (`org-link-plain-re`) is, at the start of
a word, a registered link type, a `:`, and a path: **one or more units followed by a last unit**,
so at least two. A unit is a character other than `][ \t\n()<>` or a *group*; the last unit is a
`/`, a group, or a character that is not punctuation or blank. (So `elisp:[[id:x][D]]`, one group
and nothing more, is no plain link, and its bracket link is read.) A group is an opener (`<`, `(`
or `[`), then any number of such characters or of one nested group holding only such characters,
then a closer (`]`, `)` or `>`). So in `https://[[id:x][host.name]]/path` the `[[…][…]]` is a group
of the web address: one plain link, no `id:` link, no edge. A nested group admits no blank, so in
`https://[[id:x][two words]]/y` the group fails, the plain link is `https://`, and the bracket link
after it is one, with its edge. An angle link `<https://…>` runs to its `>`, blanks and brackets
included. After a word that is no link type (`x://[[id:x]]`) there is no plain link.
The places:

- a table (every link of every row, of any kind);
- a comment line, a comment or export block, a `src` or `example` block, a fixed-width line,
  `=verbatim=` or `~code~`; a block is one also when indented in a list item, and only a line
  holding nothing but its `#+end_…` closes it;
- an export snippet (`@@html:…@@`), an inline source block, a macro call, a LaTeX fragment;
- a footnote definition that nothing references (it runs to the next definition, heading or two
  blank lines, so it can hold more than its line);
- a drawer other than a property drawer;
- a `COMMENT` subtree or an excluded-tag (`:noexport:`) subtree. The excluded tags are the words
  of **all** the `#+EXCLUDE_TAGS:` lines outside `COMMENT` subtrees together, which replace the
  default `noexport`, even when they are all empty (then no tag is excluded; vector
  `link-exclude-tags-empty-line`); a `#+TAGS:` group tag stands for its members too. A file tag that is an
  excluded tag excludes every heading: no heading, and no list item under one, is a node (an
  item before the first heading still is). The headings' text stays in the file node's body,
  where the second pass (below) reads it without the file tag, so its links are rewritten and give
  edges (vectors `link-exclude-tags-accumulate`, `link-exclude-tag-group`,
  `link-excluded-file-tag`, `excluded-file-tag-keeps-a-zeroth-item`);
- what is under a heading whose own tags include `ARCHIVE` (that exact case): its drawer, its text
  and its subheadings, none of which is a node, nor is the heading itself. The heading's own line
  is read (vectors `link-archive`, `link-archive-title`);
- content left out by selection. When the file has `#+SELECT_TAGS:` lines (outside `COMMENT`
  subtrees; the words of all of them together select) and some heading or file tag carries one of those tags, only headings carrying one,
  everything under them and their ancestors are read; every other heading is unread, and so is
  the zeroth section, apart from its property drawer (vectors `link-select-tags-in-the-body`,
  `link-select-tags-outside-the-body`);
- the value of a `ROAM_REFS` (or `ROAM_REFS+`) property, in any drawer, as org-roam reads it
  (vectors `link-roam-refs`, `link-roam-refs-own-drawer`);
- a footnote definition Org does not use: of several definitions of one label it uses the last
  one outside unread content, else the first inside (vector `link-footnote-overridden`);
- the value of an affiliated keyword other than `#+caption:`, attached to its element;
- the value of a `#+transclude:` or `#+link:` line, or of an export back-end keyword (`#+ascii:`,
  `#+beamer:`, `#+html:`, `#+html_head:`, `#+html_head_extra:`, `#+latex:`, `#+latex_header:`,
  `#+latex_header_extra:`, `#+odt:`, `#+texinfo:`).

As in Org, a `|` in a table row ends the cell, inside brackets too, so `[[id:t|a]]` written in a
table is no link: it is kept and gives no edge (vector `link-table-bar-inside-a-link`).

A link anywhere else is rewritten: in running text, markup (`*…*`), lists, quote, verse, center
and dynamic blocks, headings
of the body that are not nodes, footnote definitions, the property drawers of such headings
(`ROAM_REFS` excepted, as above), a `#+caption:`, and the other keyword lines.

**How far `=verbatim=` and `~code~` run** (Org's `org-element--parse-generic-emphasis`, which
ADR-112 follows). The mark opens after a line start, a blank or one of `-('"{`, with a non-blank
after it. It closes at the **first** such mark that has a non-blank before it and, after it, the
line end, a blank, or one of `- . , ; : ! ? ' " ) } \ [`, however many lines on, **but never past
the end of its element**, as ADR-112's parser bounds it. A heading's title and a table cell are
one line's text. A plain line break ends no paragraph. A paragraph ends where the element holding it
ends (a heading's section, a block, a drawer, a list item, a footnote definition), and before a
later line of one of these shapes; **the list is closed**. "Indented or not" means after any SPACEs
and TABs; the other shapes start at column 0:

- at column 0: a heading (stars and a SPACE), a footnote definition (`[fn:LABEL]`), a diary sexp
  (`%%(`);
- indented or not:
  - a blank line (nothing but SPACEs and TABs);
  - a list item's bullet: `-`, `+`, `*`, or digits and `.` or `)`, followed by a SPACE, a TAB or
    the line's end (no letter bullets);
  - a table row (`|`), or a table.el rule (`+---+`);
  - a comment line (`#` alone, or `#` and a SPACE);
  - a fixed-width line (`:` alone, or `:` and a SPACE);
  - a horizontal rule (five or more `-` and nothing else);
  - a keyword line: `#+` and a run of non-blanks with a `:` after its first character (a
    `#+BEGIN:` or `#+call:` line is one). Where a `[` follows the name with no blank before it and
    `]:` comes later on the line, it ends the paragraph only for `caption` and `results`;
  - a `#+begin_NAME` line whose `#+end_NAME` follows;
  - a drawer opener `:NAME:` whose `:END:` follows;
  - a `\begin{NAME}` line whose `\end{NAME}` is on it or follows;
  - a `CLOCK:` line as Org's clock element reads it (below).

**A clock line** is, after any blanks, `CLOCK:` in any letter case, at least one SPACE or TAB,
and then one of: an inactive timestamp; two of them joined by `--`, followed by a duration; or a
duration alone. Only blanks may follow. An inactive timestamp is `[YYYY-MM-DD]`, or the same with a
space and more text before the `]`. A duration is `=>`, a SPACE or TAB before and after it, then
digits, `:` and two digits. So
`CLOCK: => 1:00` is a clock line and `CLOCK: [2026-01-05] => 1:00` is not (vectors
`link-verbatim-stops-at-a-clock-line`, `link-verbatim-stops-at-a-clock-duration`,
`link-verbatim-over-a-duration-after-one-timestamp`). Two cases are not settled here, and no
vector pins them: two timestamps joined by `--` with no duration, and a timestamp whose date is
followed by text with no space between.

"Follows" means before the holding element ends. This is `org-element-paragraph-separate` with the
checks `org-element-paragraph-parser` makes (Org 9.7.11).

**A list item ends** before a non-blank line indented no deeper than its bullet (each TAB
counting 8 columns wherever it stands), and at two blank lines, and its paragraph with it (vector
`link-verbatim-stops-at-the-end-of-a-list-item`,
`link-list-item-ends-at-two-blank-lines`, `link-list-item-tab-…`). **Except inside a block or drawer:** when a line
indented deeper than the bullet, and not itself an item's line, is a `#+begin_NAME` line, a
`#+BEGIN:` line or a drawer opener `:NAME:`, and its closing line (`#+end_NAME`, `#+END:` or
`:END:`) follows in the same section, every line up to that closing line stays in the item,
whatever its indentation, two blank lines and bullets included (vectors
`link-blocks-in-a-list-item`, `link-verbatim-over-a-flush-line-of-a-block-in-a-list-item`). Nothing
else does this: a block opened on the bullet's own line, one with no closing line and a
`\begin{…}` environment leave the indentation rule in force.

A mark still open where its element ends is text, and
the links after it are read (vectors `link-verbatim-stops-at-a-…`,
`link-verbatim-ends-at-a-blank-line`). The characters that may follow a closing mark are the closing regexp of
`org-element--parse-generic-emphasis`, the same as the post-match entry of
`org-emphasis-regexp-components` (Org 9.7.11). **No other character lets a mark close**, however
much it looks like punctuation: not U+2026 (…), not a typographic quote or dash, not `>` or `]`.
So a mark followed by one stays open, and the span runs on to a later mark, taking the links
between with it (vector `link-verbatim-not-closed-before-an-ellipsis`). A blank is Emacs's
whitespace syntax: TAB, LF, FF, CR, SPACE, U+00A0, U+2000–U+200B, U+202F, U+205F and U+3000. There is no limit of one line end: that limit is
`org-emphasis-regexp-components`, which Org's highlighting reads and its parser does not. With no
such close, it is not verbatim and a link after it is read.

**A block needs its end.** A heading (stars at column 0) cannot be inside a block, so a
`#+begin_…` whose `#+end_…` lies past one is ordinary text and the links after it are read. An
indented star is not a heading.

**PATH** is read as Org reads it (a line break with the blanks around it becomes one space;
backslashes before `[`, `]` or the end are halved), and decides the kind, in this order:

1. a file name (`/…`, `~…`, `./…`, `../…`), `(ref)`, `#custom-id`, `*heading`, and a PATH whose
   scheme is in the closed list below (any letter case) are **not KB links**. The list is `http`,
   `https`, `mailto`, `eww`, `rmail`, `mhe`, `irc`, `info`, `gnus`, `docview`, `bibtex`, `bbdb`,
   `w3m`, `doi`, `file+sys`, `file+emacs`, `shell`, `news`, `ftp`, `help`, `file`, `elisp`, `ftps`,
   `attachment`, `man`, `cite`, `zotero`, `roam`;
2. everything else is a **KB link**: `id:` (any letter case), a bare id, `concept:x`, a fuzzy name,
   an unknown scheme (`foo:bar`).

A KB link is parsed as: (after `id:`) the first `|` ends the target (the store form's own
description); then the first `?` starts the query, to the end; then, **for an `id:` link only**, the
first `::` ends the id and what follows is Org's search option; then the first `#` starts the
fragment. Target and fragment are trimmed of TAB, LF, CR and SPACE; an empty fragment is none (an
empty query is kept, as `?`).

**The rewrite** of a KB link is

```
"[[" TARGET ( "#" FRAGMENT )? ( "?" QUERY )? ( "|" DESCRIPTION )? "]]"
```

TARGET and FRAGMENT are the parsed values, so from PATH **as read** (above; `id:` and the
`::search` option are gone). QUERY and DESCRIPTION are copied from the source **as written**, line
breaks and backslashes kept: QUERY is what follows the first `?` of PATH before its first `|`;
DESCRIPTION is the bracket description, else what follows the first `|` of PATH. So `[[some⏎name]]`
(⏎ a line break) is stored `[[some name]]`, but `[[id:t|a⏎c]]` is stored `[[t|a⏎c]]`, and that
store form, read again, stays byte for byte (vector `link-path-as-written`). So:

| written | stored |
|---|---|
| `[[id:x]]` | `[[x]]` |
| `[[id:x][D]]`, `[[ID:x][D]]` | `[[x\|D]]` |
| `[[id:x::#A][D]]`, `[[id:x::*A heading][D]]`, `[[id:x::some text][D]]` | `[[x\|D]]` |
| `[[id:x#2?rel=rests-on][D]]` | `[[x#2?rel=rests-on\|D]]` |
| `[[id:x::#A?rel=r][D]]` | `[[x?rel=r\|D]]` |
| `[[concept:x][D]]` | `[[concept:x\|D]]` |
| `[[x::y][D]]` (no `id:`, so no search option) | `[[x::y\|D]]` |

**A link that is not a KB link** becomes plain text, PATH as written: `DESCRIPTION (PATH)`, or
`(PATH)` with no description (`[[https://e.org][web]]` is `web (https://e.org)`, `[[file:x.png]]`
is `(file:x.png)`). A `#+LINK:` abbreviation is expanded to decide the kind, and the PATH shown is
the one written.

**A rewrite that would not read back is not made.** The replacement, read alone, must be what the
link was: one link spanning all of it, with the same target, fragment, relation, weight, confidence
and other query keys for a KB link, and no edge for any other. So a KB link whose target
holds `[` or `]`, escaped or not in the source, stays as written, and so does one whose description
or query holds an unescaped one (vectors `link-kept-bracket-in-a-target`,
`link-kept-bracket-in-a-description`), and so does `[[id:#f][D]]` (its store form would be
a custom-id link). And the rewrite of one text is all or nothing. After every replacement is made,
the whole rewritten text is read once: it must give the same edges as the text before, in order
(source node, target, fragment, relation, weight, confidence, other query keys), and hold no link
this rule would still rewrite. If it does not (a nesting of brackets such as `[[ [[https://e.org]] ]]`
does this), **none** of that text's links is rewritten.

**Kept as written is not the same as no edge.** An edge is a KB link Org renders as one, read from
the stored text. For each place a link is kept byte for byte (test
`each_place_a_link_is_kept_as_written_says_whether_it_is_an_edge`; every link vector with a
`source` carries `edge_to_t`, and a `link-edge-…` vector pins one row alone):

| kept as written in | edge |
|---|---|
| a table row | **yes** |
| a plain or angle link (`id:node`, `<id:node>`; a plain link needs two characters of path, so a bare `id:x` is text) | **yes** |
| a web address, brackets in it included (`https://[[id:x][host]]/path`) | no |
| a text whose whole rewrite was refused, or a link whose store form would not read back | **yes** |
| the node's own property drawer | **yes**, of the relation the drawer key names, not `references` (ADR-121 D5) |
| the property drawer of a heading that is no node | such a link is rewritten, not kept: **yes**, of the key's relation, and also a `references` edge, because the drawer is in the stored body |
| a `ROAM_REFS` value | no |
| a `:noexport:` or `COMMENT` subtree; under an `:ARCHIVE:` heading; content left out by selection | no |
| a comment line; a comment, export, `src` or `example` block; a fixed-width line | no |
| `=verbatim=`, `~code~`, an export snippet, an inline source block, a macro call, a LaTeX fragment | no |
| a drawer other than a property drawer; a footnote definition nothing references or Org does not use | no |
| the value of `#+name:`, `#+results:`, `#+header:` and the other affiliated keywords but `#+caption:`; of an export back-end keyword; of `#+link:` | no |
| the value of `#+transclude:` | no link edge (it is a transclusion, ADR-112 D2) |

The places where a link is rewritten give an edge too, among them a paragraph, a list item under
an ordinary heading, a footnote definition something references, and a keyword line in the body
(`#+USES: …`); the vectors `link-edge-paragraph`, `-list-item`, `-footnote` and `-keyword-line`
pin these.

**A drawer other than the property drawer gives no edge, by choice and not by Org's grammar.**
org-element parses the contents of any drawer as elements, and Org's export writes every drawer
but `LOGBOOK` by default. ADR-112 D2 decides that a non-property drawer contributes no node,
title, tag or link (logs, notes, machine state; one rule for the graph and the page, listed in the
render divergence register), so a `:USES:` drawer is text that is hashed and kept as written, and
nothing depends on it. A dependency is stated in prose or in the property drawer.

A link that is not in the stored text at all (in a heading's line, or in a keyword of a file node's
leading block) gives no edge from that node. A link that is not a KB link gives none anywhere.

**The refusal costs no edge:** edges are read from the stored text in either form, so a refused
text gives the edges it would have given (test `a_refused_rewrite_keeps_every_edge_and_is_counted`).
It does change which bytes are hashed, so it is reported: `kb_impact` (for the anchor and the reached
nodes) and `kb_suggestions` (for the listed rows) carry
`links_kept_as_written: [{id, text, reason}]`, one row per refused text (`body` or
`continuation`), and `--dump-inputs` puts the same on the node's line. `reason` is the check that
failed: `kept as written: the rewritten text would give other edges`, or `… would still hold a link
to rewrite`. Links kept by the rules above (a table, a `:noexport:` subtree) are not refusals and are
not listed.

**Two passes.** The rule, its all-or-nothing check included, is applied to the whole file, with what
the file declares, and then again to each node's body and to each continuation piece read alone, with
only the default settings (excluded tag `noexport`, no selection tags, no `#+LINK:`
abbreviations; a line that declares one and is in the text itself counts). The second pass is what a later reader of the
stored body sees; it changes something only where the first could not: when the file-wide rewrite
was refused as a whole, and where a declaration outside the body (`#+filetags:`,
`#+EXCLUDE_TAGS:`) had kept a link unread that reads as a link in the body alone. So under
`#+EXCLUDE_TAGS: private` both are rewritten: a link under a `:noexport:` heading by the first pass
(the file says `noexport` is not excluded), a link under `:private:` by the second (the body alone
does not say `private` is). Likewise a `#+SELECT_TAGS:` line in the leading block is not in the
body, so what it left unread is rewritten by the second pass and gives edges; written further down,
it is part of the body, and both passes leave that content unread.

**What the vectors pin.** The vectors with a `source` pin these rules, the all-or-nothing
read-back and a list item node among them, one case each: a vector is evidence for its case, not
for every text the rule covers.

**A body written by an older release** may still hold other forms; the hash is over what is stored.

**Refusals.** No hash is given for a node whose continuation is not known (one materialised from its
CRDT document and not yet read from its store: hashing it as empty would give a heading node a
second, wrong hash), for a KB whose types do not compose (ADR-121 D3: type features are refused, and
which properties are claims is not known), or for a kind that resolves to two declarations
(ADR-114 D3). Each is an error with its reason, never a hash of a guess.

**Why each choice.**
- *Over fields, not over the file's text.* A native KB has no file; its node is CRDT state
  (ADR-093). One definition must serve both, so it reads the projection. The reference
  implementation that the specification's draft carried hashed the file's lines; it changes to this
  definition, and the vectors are the reference.
- *Netstrings.* An unambiguous frame that every language writes in three lines: no JSON escaping
  rules to agree on (serde_json and Python's `json` differ on several), no separator a field could
  contain. The vectors `framing` and `framing-shifted` pin that moving bytes between fields moves
  the hash.
- *128 bits.* A stamp is written once per dependency into a drawer a person reads, so the hash is
  kept short; but a cross-KB stamp (M7) lets someone who can write the target and not the source
  look for a second preimage, which at 64 bits is within reach of a determined party and at 128 is
  not. The draft's 16 hex digits are rejected for that reason.
- *Text normalisation, but only of what a reader does not see:* line endings, blanks at a line's
  end, blank lines at the edges. Collapsing blank runs inside (as the draft did) is rejected: it
  changes Org's reading of a list.
- *A version prefix.* A change of any rule is a new scheme (`c2:`) with a new name, never an edit
  of this one. A stamp of a scheme the engine does not compute reads as never checked (M2), and a
  release that adds a scheme re-stamps each fresh pair (old hash equal to the target's old-scheme
  hash) under the new one in the same pass.

**Known limit.** The store form is all or nothing per text (D1a): an edit that adds a pathological
nesting of brackets to a node can make the store keep that node's other links as written, which
moves its stored body and its hash. It errs towards a mark that a reader dismisses, never towards a
missed change.

**Confidentiality.** A claim hash is unkeyed, so it confirms a guess at a short note's content
(ADR-116 D3's reason for keying its own hash). It is therefore shown only where the node may be read:
the `kb_claim_hash` tool is residency-gated on its node (ADR-048), a stamp lives in a note of the
same KB, and a cross-KB stamp (M7) is written only into a KB whose readers may read the target. The
daemon never computes one for an E2E KB (it is key-blind); the client does.

### D2. Which properties are claims: a `claim` column in ADR-121's property schema

A kind's property schema (ADR-121 D4) gains an optional column, `claim`: `yes`, `no`, or empty (no).
Only `yes` counts; a schema without the column has no claim-bearing property, so every existing type
note reads as before.

```org
* Kind decision
:PROPERTIES:
:DECL: kind
:NAME: decision
:END:
| property | required | value  | claim |
|----------+----------+--------+-------|
| status   | yes      | string | yes   |
| owner    | no       | string |       |
```

- A kind's claim keys are its own `claim: yes` rows and those of every kind it `:INCLUDES:`
  (transitively), resolved through the composed schema (`mae_kb::claim::claim_spec`). A node whose
  kind no type declares has none: only its title, tags and text count. A KB with no type
  note has none either.
- Claim keys are a type feature, so ADR-121 D3's refusal applies: while any of the KB's type notes
  has a declaration error (a type that is in no map is one, D16), no claim hash is given for any of
  its nodes. Hashing with the keys of a broken type would move every stamp when it is fixed.
- `claim: yes` on a key in the never-claim list (D1) is a declaration error, `reserved-claim`:
  stamping a review must never move the hash other notes compare against. `claim: yes` on a
  property whose `location` is a table, or any other cell text, is `bad-claim` (a table field is
  body text, which the hash covers already).
- **A kind names its state property** with `:STATE: <key>` in its declaration's drawer (one key).
  **The closest declaration on each `:INCLUDES:` path wins:** a kind's own `:STATE:`, else that of
  each kind it includes, looking further only past a kind that declares none. So where `a` includes
  `b` (state `x`) and `b` includes `c` (state `y`), `a`'s state is `x`. Two paths that end at
  different keys are refused. The state property is hashed by the state hash only: `claim: yes` on
  it is `bad-claim`, whether the row and the `:STATE:` are in one kind or one is inherited, and a
  `:STATE:` naming a never-claim key is `reserved-claim`.

  ```org
  * Kind question
  :PROPERTIES:
  :DECL: kind
  :NAME: question
  :STATE: answer-status
  :END:
  ```
- **Consequence:** a type change that marks a property claim-bearing, or names another state
  property, moves the hashes of every node of that kind that holds the property with a value. M2
  reports such marks with the cause `type-changed`, so a reader can tell them from a content change.

### D3. The review trace lives in the source note's own drawer

Draft 1 of the specification kept the trace in a store-only sibling relation. **Decided instead
(2026-12-24): for every KB, the trace is ONE property in the SOURCE node's drawer:**

```org
:LINK-CHECKED: decision-loan-period=c1:… fines-table=c1:…
```

- **Why in the note.** A file-backed KB rebuilds its store from its files, so a trace kept only in
  the store would be lost at every rebuild and would not be under version control. In a native KB
  the property is carried by the node CRDT (ADR-093), so it syncs and is in the node's history
  (ADR-106, ADR-116). One place, for both kinds of KB.
- **Why not inside the link.** Links are never rewritten. Outside tools read what follows `id:` as
  the target (measured: 92 scripts on the private corpus do), and every "still true" would rewrite
  a line of prose.
- **Requirement 1: the trace is in the note itself.**
- **Requirement 2: stamping never moves the hash other notes compare against.** `link-checked` is
  on the never-claim list (D1), so a stamp changes the source's version hash and history, never its
  claim hash: its own dependents are not marked by a review (R2, early cutoff). Pinned by
  `stamping_link_checked_moves_no_claim_hash` (ingesting the fixture before and after a baseline)
  and the property test `excluded_fields_never_move_it`.
- **Requirement 3: a declared dependency with no stamp is reported as "never checked"**, apart from
  "stale". A first baseline stamps them all; it is not a review and is not counted as one (M6).
- **Format.** Pairs `DST=HASH`, separated by one SPACE, sorted by DST in byte order; DST is the
  target's node id as the link names it (M7: identity-qualified across KBs). HASH is the target's
  claim hash, or, when some propagating relation to it is declared `on state` (D4), its claim hash
  and its state hash joined by `+` (`c1:…+s1:…`). Read by splitting on blanks, then at the last `=`
  (a hash holds none). A link whose target id holds a blank cannot be stamped and is reported as
  such.
- **A pair whose link is gone is ignored, and dropped at the next stamp of that note.** One pair
  per target, whatever the number of propagating relations to it.
- **Who and when** are the note's history (ADR-116's editors) or its version control, not a second
  property.
- **Concurrent stamps fail safe.** The trace is one property value, so two peers stamping different
  targets of one note at once keep one of the two (last writer wins per key); in git, the drawer line
  conflicts. Either way a lost pair reads as stale or never checked again: a review is asked twice,
  never skipped.

### D4. What propagates (M2)

A relation declaration (ADR-121 D5.6) gains `:PROPAGATES: target->source` (the source was written
against the target) or `none`; `derived` adds that the source is produced by a generator (M5). An
undeclared relation and an untyped link propagate nothing: a KB opts in (R3).

**Content by default, state only when declared.** A propagating relation compares the claim hash.
`:PROPAGATES: target->source on state` compares the state hash too, for a dependent that rests on
the item's state (a schedule that waits on a task, a plan that waits on an answer), not prose that
cites it. Measured: none of 24 marks raised by a status word alone needed an edit (D1).

**A default relation per section.** `:SECTION: Rests on` on a relation declaration makes a link
written with no `rel` key inside a section of that title take that relation. This fits ADR-121 D1
(a type interprets the projection, never shapes it): the link stays a `references` edge in `links`,
and the type layer reads it as the declared relation at query time, as it reads a bare reference
(D5.8). It is also the form Emacs and org-roam can follow (`id:x?rel=r` is not, ADR-121 D5.3).

- The section is the outermost heading that encloses the link inside the source node's own text
  (for a file node, a level-1 heading; for a heading node, its child headings). A link before any
  heading has no section. Titles compare through ADR-114 D3's match key.
- A `rel` key written on the link always wins, `rel=references` included, so the projection must
  record whether `rel` was written (the parsed link's default is `references` today and does not
  say): part of M2.
- Two relations declaring one section is a declaration error, never the first one read.

### D5. Stale is a query; marks are its cached rows (M2)

- `stale(src, dst, rel)` := `rel` propagates and the stamp for `dst` in `src`'s `:LINK-CHECKED:`
  differs from `claim_hash(dst)` now. **States:** `fresh`, `stale`, `never-checked` (no stamp, or a
  stamp of another scheme), `target-gone` (no node `dst`), `unknown` (the target's KB is not loaded:
  never "clean", M7).
- **One trace per dependency.** Where a KB type already keeps, by another means, a record that a
  dependent was reviewed against its target's present content (a reviewed-against stamp in a
  property, a review log), that record is the trace, and no `:LINK-CHECKED:` pair is written for
  it. The relation declares `:TRACE: <hook>`: a hook registered in the user's or the KB's layer (as
  M5's generators are, and as ADR-112 D6's derivation hooks are; the type only names it and is never
  evaluated) that, given (src, dst), returns "checked against hash H" (a claim hash, or claim and
  state for an `on state` relation) or "not checked", and optionally writes a review. The stale
  query reads the hook's answer exactly as it reads a pair; "mark reviewed" calls the hook's writer
  and is refused, saying so, when the hook has none. Measured: 8 of the 59 dependents were already
  answered by such a stamp that a separate list did not read.
- **"Mark reviewed"** stamps the target's current hash into the source, through the write path
  (ADR-092), as a person or as an agent (recorded as the reviewer in history). One command; it
  serves both "still true" and "updated".
- **An edit of the dependent does not clear its own mark.** An edit is not evidence that the reader
  looked at what changed; only "mark reviewed" stamps. (Kept from the reference implementation:
  editing the lending-desk note after the decision changed leaves the pair as it was.)
- The query runs over stored state, so a full pass after downtime finds every mark without any
  event. Its rows are written to the suggestion queue, category `suspect-link`, keyed by
  (node, category, cause) where the cause carries the target and the hash it changed to, so a
  second change replaces the first row instead of being dropped as a duplicate. Each row carries
  the old and new hash, when, a one-line summary of the change, and the rule that raised it. The
  queue is a cache of the query: deleting it loses nothing.
- Surfaces: an agenda filter `suspect`, and the rows through `kb_suggestions` (D8).
- **Acceptance:** the reference implementation's expected states for the fixture
  (`docs/verification/fixtures/propagation/expected-1..5.jsonl`: initial, after a baseline, a
  decision changed, one dependent marked still true, that dependent edited) are the engine's,
  row for row (`src`, `dst`, `rel`, `state`). `notes-after-baseline/` carries stamps in the
  draft's 16-digit format: M1 uses it only to show that a stamp moves no claim hash; M2's test
  stamps its own baseline.

### D6. Change events, for promptness only (M3)

One emit point covering the node mutator, file ingest and the daemon's projection, carrying
`(kb, node id, cause, old claim hash, new claim hash)`; in the editor the existing `after-kb-change`
hook with those values bound, in the daemon a handler on the change feed. The default handler
computes the direct dependents (one reverse step over propagating relations, never the closure, by
R2) and upserts their rows. A periodic full pass runs the same query, so a missed event costs time,
not correctness. Marks are not node writes; a handler that writes a node is cut off after one
generation per cause.

### D7. Later milestones, in order

- **M4, retired claims: supersession as an act.** The writer of a new fact declares, in the note's
  own text (a property or a section the KB type names), the literal phrases it retires. Any node
  still holding one is marked `retired-claim`, naming the note that retired it, by a state query
  over full text, so a phrase that comes back later is caught too. Exempt: records (kinds the type
  declares as records: logs, minutes, sources), sections the type declares as records (headings
  such as a revision history inside a living note: every unit under such a heading), and the
  declaring note. A record section is declared by heading title, compared through ADR-114 D3's
  match key, as D4's `:SECTION:` is; it is read at query time and never shapes the projection.
  Measured on 44 natural cases: with the phrase known, 23 were found (links found 3); in 21 of
  those 23 the fact's home had never held the wrong value, so a sweep triggered by removal would
  have fired in 2. The declaration is the missing act, which is why this comes before any
  automatic sweep.
- **M5, shown values first, then derived notes and quotations.** *Shown values* come first because
  they need no trace: a node of a kind the type declares value-bearing holds one value in a declared
  property, and a link to it whose text is a value must show that one. For each link to a
  value-bearing node, the text is the value, the node's title, or words that carry no value;
  anything else is marked `shown-value-differs` with both values. A state query, exact. Measured:
  where a tool already compared (one folder), 815 of 815 such links were right; elsewhere nothing
  compared, and 6 of the 19 links that showed a value showed an old one a month after it changed.
  Then derived notes: a note with `derived-from` links and a registered generator
  records its inputs' hashes (and the generator's own identity) when produced; stale when any
  differs; rebuilt by the engine without asking, as the content is mechanical; marked like any
  other when no generator is registered. A quotation with a link to its source is checked against
  the source's text (`quote-missing`).
- **M5b, helpers for the undeclared.** When a node of a kind the type declares decision-bearing
  changes, its writer is offered the nearest unlinked notes as "check these" (a helper for M4,
  never a mark; measured: a plain lexical search with the new text put a stale note in the first ten
  for about 3 cases in 10). The automatic retired-value sweep (specific tokens that left the note and
  still stand elsewhere) comes last, for renames and version changes.
- **M6, yield.** Per relation and per sweep: raised, accepted, dismissed, open, median age; a rule
  under a set yield after a set number of closed marks goes quiet; a new rule runs dry first.
- **M7, where people read.** A count in the node's status ("needs review: N") for the web view;
  cross-KB targets read through the federated layer.
- **M8, co-change hints** from history: notes usually edited with this one, offered at save time.

### D8. M1: three reads, for Scheme and MCP, returning values

| MCP tool | Scheme | Returns |
|---|---|---|
| `kb_impact {id, spec, max_nodes?, kb?}` | `(kb-impact ID SPEC [MAX-NODES])` | `{id, spec, relations, depth, max_nodes, max_paths, reached: [{id, hops}], paths: [[{src, dst, rel, origin}]], cycles, truncated, withheld, links_kept_as_written}` |
| `kb_claim_hash {id, kb?}` | `(kb-claim-hash ID)` | `{id, claim_hash, scheme, state_hash, state_scheme, kind, claim_keys, state_key}` |
| `kb_suggestions {category?, status?, limit?, kb?}` | `(kb-suggestions [CATEGORY [STATUS [LIMIT]]])` | `{status, category, total, withheld, truncated, suggestions: [{node_id, suggestion_id, category, message, suggested_action, confidence, status, created_at}], links_kept_as_written}` |

- One payload per read, built in `mae_kb::propagation` and returned by both surfaces; Scheme gets
  it as `(json-decode)` gives it (objects as alists, arrays as vectors), as `lsp_dap.rs` does.
- `impact` is ADR-121 D8's one traversal core (`traverse::impact_kb_store`, now over any
  `KbStore`), bounded by the spec's depth and by a node budget (`max_nodes`, clamped to the default
  10,000, never raised). `truncated` says when a budget ran out; a missing node or a bad spec is an
  error, never an empty impact (ADR-086).
- The suggestion list is the store's `hygiene_suggestions`, the queue the daemon's hygiene scan
  writes and `kb/hygiene_report` lists, through one row shape (`HygieneSuggestion::to_json`), at
  most 1,000 rows a call (100 by default) with the total.
- **All three are ReadOnly reads in the Knowledge category, and write nothing.** Residency:
  `kb_claim_hash` is SingleTarget; `kb_impact` and `kb_suggestions` are SingleTargetFilterable,
  withholding every node of a `LocalModelsOnly` KB that is not seed content from the walk (and any
  path naming it) or the queue, and counting it in `withheld`. The Scheme primitives read the
  primary store and have no per-call filter, so `eval_scheme` code naming them is refused while any
  KB is restricted (`SENSITIVE_SCHEME_KB_PRIMITIVES`).

## Consequences

- A script can ask "who rests on this", "what does a dependent compare against" and "what is
  marked", and get values, on both surfaces.
- ADR-121's property schema has a seventh column; type notes without it read unchanged.
- The KB's types now affect a hash that is stored in other notes: a change to a `claim` column is a
  content-affecting change for the nodes it covers (D2), to be reported as such in M2.
- `KbStore` gains five read methods (typed edges, the kind index, the suggestion queue), each
  `NotSupported` by default and answered by `CozoKbStore`, so the editor's `dyn KbStore` and the
  daemon read through one function each. The type-note reading moves from the daemon into
  `mae_kb::types::type_note_reading`, shared by the floor model and the claim hash.

## Rejected

- **The todo state in the claim hash** (the specification's first drafts): a status word moving
  marked every citing note, and none of 24 such marks needed an edit (D1).
- **A second trace beside a type's own** (D5): two lists asking one question disagree, and the one
  nobody reads goes stale.
- **A store-only trace relation** (draft 1): lost at a file-backed KB's rebuild, outside version
  control (D3).
- **The trace inside the link** (`?checked=…`): rewrites prose on every review, and breaks every
  outside reader of `id:` links (D3).
- **The version hash as the claim hash:** it covers every property, so a stamp would move it and
  mark every dependent of every reviewed note (R2 broken).
- **A file node's hash covering the heading nodes inside it** (the draft reference
  implementation's choice): a native KB has no such nesting, so the two kinds of KB would disagree;
  and a change in one heading would mark every dependent of the file. A dependent that relies on a
  heading links that heading.
- **NFC, 64-bit truncation, collapsed blank runs, JSON framing:** D1.
- **Marking every backlink:** a flood (measured, Context).

## Phases

Each starts with a test that fails.

| # | Milestone | Proves |
|---|---|---|
| M1 | `claim_hash` and `state_hash` (D1, D2); `impact`, the hashes and the suggestion list as Scheme and MCP reads (D8) | a script can ask "who depends on this" and "what is marked" |
| M2 | the `:LINK-CHECKED:` trace with the stale query and "mark reviewed"; relations declared as propagating (content by default, `on state` when declared), with a default per section; a type's own trace read through a `:TRACE:` hook; category `suspect-link`; the agenda filter (D3–D5) | staleness as a query, correct after downtime |
| M3 | the change event with its five values, fired from the mutator, ingest and projection; the default handler (D6) | promptness; the hook is real |
| M4 | retired claims: the declaration in the note, the state query over full text, the exemption of records (record kinds and record sections) | the commonest natural case |
| M5 | shown values compared with their value-bearing target (first, no trace needed); derived notes: input traces, stale query, rebuild through a registered generator; the quotation sweep | the build graph |
| M5b | related notes offered at the moment of writing; the automatic retired-value sweep | helpers for the undeclared |
| M6 | yield per rule, the quiet threshold, dry-run for a new rule | rules that can be trusted |
| M7 | the count in the node status for the web view; cross-KB targets | the mark is seen where people read |
| M8 | co-change hints from history | |

**Acceptance, every milestone:** a reference implementation outside the engine, written from this
ADR, gives the expected answer for the fixture KB and for copies of real KBs, and the engine's
equals it. For M1 the example `propagation_m1` over a directory of notes prints the engine's answers,
and `--dump-inputs FILE` writes the exact inputs it hashed, so a disagreement can be placed in the
projection (D1, D1a) or in the hash. **Re-derivation:** reimporting an unchanged KB moves no claim hash and raises no mark.
**Downtime:** targets changed while the daemon is stopped are marked when it starts, with no event.
**Early cutoff:** A rests on B rests on C; change C and only B is marked; mark B still true and A
never is; edit B and A is. **Replacement:** C changed twice leaves B one row, with the second hash.
**Flood budget and natural-case recall** are reported per rule; planted cases never stand in for
natural ones.

## Adversarial tests (principle #14), M1

- `claim_hash_matches_the_outside_reference_vectors`: the vectors (both hashes, both
  payloads), computed from D1 and not by the engine, with pairs that must
  be equal (normalisation, folding, excluded properties, a status word moved) and pairs that must
  differ (NFC against NFD, bytes moved between fields, the state hash when the status moves, a key
  that is one kind's state and another's claim). A second outside implementation, also from the
  text alone, agreed on those that existed when it ran; several were added to separate the readings
  of this text that it found (trim sets, the order of the TEXT steps, sort order, lf in values,
  comment lines, the store form).
- `org_sources_project_to_their_vectors_inputs_and_dump_back_to_the_same_hash`: the vectors that
  carry org source are ingested, and the stored fields and hash equal the vector's (D1, D1a);
  `a_noexport_subtree_is_text_that_is_hashed_and_carries_no_edge`.
- `re_ingesting_unchanged_text_moves_no_claim_hash`, `a_crdt_round_trip_through_the_store_moves_no_claim_hash`:
  re-derivation, on the fixture's real files.
- `stamping_link_checked_moves_no_claim_hash`: the fixture before and after a baseline, with the
  stamps checked present in a file node's drawer and a heading node's.
- `excluded_fields_never_move_it`, `every_included_field_moves_it` and
  `the_state_hash_moves_with_the_state_and_nothing_else`: property tests over generated nodes, in
  every direction; `a_todo_keyword_moves_the_state_hash_and_not_the_claim_hash` through the real
  ingest, and `a_question_answered_moves_its_state_hash_only` through a type's `:STATE:`.
- The kbtypes `claim` column and `:STATE:`: `an_engine_written_key_is_never_a_claim`,
  `a_table_field_cannot_be_a_claim`, `a_kind_names_its_state_property_and_it_cannot_also_be_a_claim`.
- Residency: `kb_impact_withholds_restricted_non_seed_nodes_and_counts_them`, and the same for the
  queue.
- Declared mutants: `mutants/claim-hash.toml`, one per invariant.
