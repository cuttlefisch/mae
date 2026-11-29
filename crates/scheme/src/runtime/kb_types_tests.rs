//! ADR-121 D2's Scheme primitives over a real editor and KB store: the note
//! as stored is the note read, a definition updates one note, and a note with
//! prose is never rewritten. The full path the helper's crate cannot run is
//! pinned here: tree → org → the KB's parse → the KB's export → read → tree.

use super::*;
use crate::runtime::SchemeRuntime;
use mae_core::Editor;

const SHOP: &str =
    include_str!("../../../../shared/kb/tests/fixtures/kb-types/shop/type-shop-map.org");

fn editor() -> Editor {
    let mut editor = Editor::new();
    let store = mae_kb::CozoKbStore::open_mem().unwrap();
    store.seed_type_system().unwrap();
    editor.kb.store = Some(std::sync::Arc::new(store));
    editor
}

/// Through the KB and back, as `define-kb-type` and `kb-type` take it.
fn through_the_kb(t: &Tree) -> Tree {
    let org = tree::tree_to_org(t).unwrap();
    let node = mae_kb::org::parse_org(&org).expect("a type note parses");
    let text = mae_kb::export::node_to_org(&node);
    tree::to_tree(&mae_kbtypes::read(&text).ty)
}

fn shop_tree() -> Tree {
    tree::to_tree(&mae_kbtypes::read(SHOP).ty)
}

/// The first kind's first vocabulary value, relabelled.
fn relabel_first_value(t: &mut Tree, label: &str) {
    let Some(Tree::List(mut kinds)) = assoc_get(t, "kinds").cloned() else {
        return;
    };
    let value = kinds.first_mut().and_then(|k| match k {
        Tree::Assoc(k) => k.iter_mut().find(|(n, _)| n == "values"),
        _ => None,
    });
    if let Some((_, Tree::List(values))) = value {
        if let Some(Tree::Assoc(v)) = values.first_mut() {
            if let Some(slot) = v.iter_mut().find(|(n, _)| n == "label") {
                slot.1 = Tree::Str(label.into());
            }
        }
    }
    set(t, "kinds", Tree::List(kinds));
}

fn assoc_get<'a>(t: &'a Tree, key: &str) -> Option<&'a Tree> {
    match t {
        Tree::Assoc(e) => e.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

fn set(t: &mut Tree, key: &str, value: Tree) {
    if let Tree::Assoc(e) = t {
        match e.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => e.push((key.to_string(), value)),
        }
    }
}

#[test]
fn a_tree_survives_the_kbs_parse_and_export() {
    let shop = shop_tree();
    assert_eq!(through_the_kb(&shop), shop, "the shop fixture");

    // Lowercase, unsorted file keys come back canonical (upper case, sorted).
    let mut messy = shop.clone();
    set(
        &mut messy,
        "props",
        Tree::Assoc(vec![
            ("map_facet".into(), Tree::Str("layer".into())),
            ("map".into(), Tree::Str("in".into())),
        ]),
    );
    let back = through_the_kb(&messy);
    assert_eq!(back, shop, "canonical");

    // A vocabulary value whose label holds a space.
    let mut spaced = shop.clone();
    relabel_first_value(&mut spaced, "Physical layer");
    assert_ne!(spaced, shop, "the label was changed");
    assert_eq!(through_the_kb(&spaced), spaced);
}

/// A tree through Scheme and back writes the same note. Not the same tree: an
/// empty association list is the empty list in Scheme, so an empty assoc comes
/// back as an empty list, which the writer takes for one.
#[test]
fn a_tree_and_its_scheme_value_are_one() {
    let shop = shop_tree();
    let back = value_to_tree(&tree_to_value(&shop), "").unwrap();
    assert_eq!(
        tree::tree_to_org(&back).unwrap(),
        tree::tree_to_org(&shop).unwrap()
    );
    let rows = Tree::List(vec![
        Tree::List(vec![Tree::Str("a".into()), Tree::Str("b".into())]),
        Tree::List(vec![Tree::Str("c".into())]),
    ]);
    assert_eq!(
        value_to_tree(&tree_to_value(&rows), "").unwrap(),
        rows,
        "rows are lists"
    );
}

#[test]
fn kb_type_of_a_note_that_is_not_there_is_false_and_a_bad_name_is_an_error() {
    let mut rt = SchemeRuntime::new().unwrap();
    rt.inject_editor_state(&editor());
    assert_eq!(rt.eval(r#"(kb-type "shop-map")"#).unwrap(), "#f");
    assert!(rt.eval(r#"(kb-type "Shop Map")"#).is_err());
    assert!(rt.eval(r#"(kb-type "native:x")"#).is_err());
}

/// Defined, read, defined again from what was read: one note, the second
/// definition's content, and the value read back equal to the one written.
#[test]
fn define_kb_type_writes_one_note_and_kb_type_reads_it_back() {
    let mut rt = SchemeRuntime::new().unwrap();
    let mut editor = editor();
    rt.inject_editor_state(&editor);
    rt.vm_mut()
        .define_global("shop", tree_to_value(&shop_tree()));
    assert_eq!(
        rt.eval(r#"(define-kb-type "shop-map" shop)"#).unwrap(),
        "()"
    );
    rt.apply_to_editor(&mut editor);
    rt.inject_editor_state(&editor);
    let stored = editor.kb_resolve_node("type:shop-map").expect("written");
    assert_eq!(stored.kind_str(), "kb-type");
    let first = rt.eval(r#"(kb-type "shop-map")"#).unwrap();
    assert!(first.contains("Shop map"), "{first}");

    let before = editor.kb.primary.len();
    rt.eval(r#"(define-kb-type "shop-map" (kb-type "shop-map"))"#)
        .unwrap();
    rt.apply_to_editor(&mut editor);
    rt.inject_editor_state(&editor);
    assert_eq!(editor.kb.primary.len(), before, "updated, not duplicated");
    assert_eq!(rt.eval(r#"(kb-type "shop-map")"#).unwrap(), first);
}

#[test]
fn define_kb_type_refuses_an_alist_naming_another_note() {
    let mut rt = SchemeRuntime::new().unwrap();
    rt.inject_editor_state(&editor());
    let err = rt
        .eval(r#"(define-kb-type "a" (list (cons 'id "type:b")))"#)
        .unwrap_err();
    assert!(format!("{err:?}").contains("type:b"), "{err:?}");
}

/// A hand-written type note with prose is refused when the write is applied,
/// and left exactly as it was.
#[test]
fn define_kb_type_never_rewrites_a_note_with_prose() {
    let mut rt = SchemeRuntime::new().unwrap();
    let mut editor = editor();
    let with_prose = SHOP.replacen(
        "#+title: Shop map\n",
        "#+title: Shop map\n\nWhy this type exists.\n",
        1,
    );
    editor
        .kb_write_node_source(None, "type:shop-map", &with_prose)
        .unwrap();
    let before = editor.kb_resolve_node("type:shop-map").unwrap().body;
    rt.inject_editor_state(&editor);
    rt.vm_mut()
        .define_global("shop", tree_to_value(&shop_tree()));
    rt.eval(r#"(define-kb-type "shop-map" shop)"#).unwrap();
    rt.apply_to_editor(&mut editor);
    assert_eq!(
        editor.kb_resolve_node("type:shop-map").unwrap().body,
        before
    );
    assert!(
        editor.status_msg.contains("holds prose"),
        "{}",
        editor.status_msg
    );
}
