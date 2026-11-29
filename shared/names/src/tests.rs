//! The key is stored identity: each awkward name's key is spelled out.

use super::{fold_key, nfd_len};

#[test]
fn the_key_of_each_awkward_name_is_pinned() {
    for (name, key) in [
        ("Straße", "strasse"),
        ("\u{130}", "i\u{307}"),
        ("\u{131}", "\u{131}"),
        ("e\u{301}", "\u{e9}"),
        ("\u{e9}", "\u{e9}"),
        ("ΣΑΣ", "σασ"),
        ("\u{3c2}", "\u{3c3}"),
        ("\u{1fb3}", "\u{3b1}\u{3b9}"),
        ("\u{212a}", "k"),
        ("\u{fb01}", "fi"),
        ("UBICACI\u{d3}N", "ubicaci\u{f3}n"),
    ] {
        assert_eq!(fold_key(name), key, "{name:?}");
    }
}

#[test]
fn canonically_equivalent_names_share_a_key_and_an_nfd_length() {
    let (nfc, nfd) = ("Ubicaci\u{f3}n", "Ubicacio\u{301}n");
    assert_ne!(nfc, nfd);
    assert_eq!(fold_key(nfc), fold_key(nfd));
    assert_eq!(nfd_len(nfc), nfd_len(nfd));
    assert_eq!(nfd_len(nfc), "Ubicacio\u{301}n".len());
}
