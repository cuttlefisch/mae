//! The caseless key is stored identity (attachment names, `nodes.kind_key`,
//! KB-type labels): these pin what it computes, spelled out, so moving or
//! re-implementing it cannot change a key silently.

use super::fold_key;

/// `(name, key)`: awkward names and the key full default case folding gives,
/// with no locale.
pub(crate) const AWKWARD: &[(&str, &str)] = &[
    ("Straße", "strasse"), // ß folds to ss (lowercase keeps ß)
    ("STRASSE", "strasse"),
    ("\u{130}", "i\u{307}"), // Turkish İ: i plus a combining dot, never Turkic i
    ("\u{131}", "\u{131}"),  // dotless ı folds to itself
    ("e\u{301}", "\u{e9}"),  // NFD input ...
    ("\u{e9}", "\u{e9}"),    // ... and NFC input: one key
    ("\u{c9}", "\u{e9}"),    // É
    ("ΣΑΣ", "σασ"),
    ("\u{3c2}", "\u{3c3}"),         // final sigma ς folds to σ
    ("\u{1fb3}", "\u{3b1}\u{3b9}"), // ᾳ: U+0345 folds to ι once decomposed
    ("\u{212a}", "k"),              // KELVIN SIGN, by its canonical decomposition
    ("\u{fb01}", "fi"),             // the ﬁ ligature, by full folding
    ("UBICACI\u{d3}N", "ubicaci\u{f3}n"),
    ("Ubicacio\u{301}n", "ubicaci\u{f3}n"),
];

#[test]
fn the_key_of_each_awkward_name_is_pinned() {
    for &(name, key) in AWKWARD {
        assert_eq!(fold_key(name), key, "{name:?}");
    }
}

#[test]
fn this_path_and_mae_names_give_one_key() {
    for &(name, _) in AWKWARD {
        assert_eq!(fold_key(name), mae_names::fold_key(name), "{name:?}");
        assert_eq!(super::nfd_len(name), mae_names::nfd_len(name), "{name:?}");
    }
}
