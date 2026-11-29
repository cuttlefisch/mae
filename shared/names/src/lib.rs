//! mae-names: MAE's one caseless key for names.
//! @stability: stable
//!
//! Every place that asks "are these two names the same?" asks [`fold_key`]:
//! attachment file names (ADR-115 D4), node kinds (ADR-114 D3) and KB-type
//! labels and table keys (ADR-121 D4). One definition, so the answer never
//! depends on which code asked. The key is stored identity: a change to what
//! it computes is a migration, never a refactor.
//!
//! A crate of its own so that a pure crate (`mae-kbtypes`, which the browser
//! builds too) can use it without the CRDT crate, and without adding Unicode
//! case-folding data to `mae-org`'s WASM.

use icu_casemap::CaseMapper;
use unicode_normalization::UnicodeNormalization;

/// Two names that are one file on a case-insensitive or
/// normalization-insensitive filesystem (APFS and NTFS by default, many
/// mounts) share this key: Unicode canonical caseless matching (Unicode
/// §3.13, D145), `NFD(toCasefold(NFD(name)))`, written in NFC.
///
/// `toCasefold` is full default case folding, the C and F mappings of
/// `CaseFolding.txt`, from ICU4X's compiled data. Not `str::to_lowercase`:
/// lowercase keeps `ſ` and `s`, `ς` and `σ`, `ß` and `ss` apart, and folding
/// does not. Not the Turkic (T) mappings either, and no locale anywhere, so
/// every peer computes the same key for the same name: `İ` folds to `i` plus
/// a combining dot (not to `i`), and dotless `ı` folds to itself. Unicode
/// keeps case folding stable for assigned characters, so a peer on an older
/// Unicode release only differs on characters it does not know yet.
///
/// The NFD before folding is what makes folding see a character's decomposed
/// marks (`U+0345` folds to `ι` only once separated); the NFC after it is
/// only the spelling of the key, as NFD and NFC are each one-to-one on
/// canonically equivalent strings.
pub fn fold_key(name: &str) -> String {
    let decomposed: String = name.nfd().collect();
    CaseMapper::new()
        .fold_string(&decomposed)
        .nfc()
        .collect::<String>()
}

/// Length in UTF-8 bytes of `name`'s NFD form: what APFS stores, so the
/// bytes it counts against `NAME_MAX`.
pub fn nfd_len(name: &str) -> usize {
    name.nfd().map(char::len_utf8).sum()
}

#[cfg(test)]
mod tests;
