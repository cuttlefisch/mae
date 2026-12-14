use super::*;

/// pandoc 3.7's tree for `tests/fixtures/images.html`, captured with
/// `pandoc --sandbox --from=html --to=json`: real output, not a shape
/// written by hand.
const FIXTURE: &str = include_str!("../tests/fixtures/images.pandoc.json");

/// The SHA-256 of the fixture's attachment bytes: "png", "jpg", "svg".
const PNG: &str = "8f8cbb7dcf46e0bc7d53265749a6c17d116093a6ba95e442764060c76fd4a86c";
const JPG: &str = "f8146b6cb4961f87a1519047b8c83402754ed108ade55457d43166e564b7b4fe";
const SVG: &str = "acdb1373d1761939cb5daa3332223298529581464a90afae39927e7aef8edd46";

fn attachments() -> Attachments {
    [(PNG, Some("png")), (JPG, Some("jpg")), (SVG, None)]
        .into_iter()
        .map(|(h, e)| (h.to_string(), e.map(str::to_string)))
        .collect()
}

fn targets(v: &mut Value) -> Vec<String> {
    let mut out = Vec::new();
    visit(v, &mut |img| {
        out.push(image_target(img).unwrap().as_str().unwrap().to_string());
    });
    out
}

#[test]
fn every_image_is_an_attachment_file_or_refused_and_nothing_of_a_source_survives() {
    let mut doc: Value = serde_json::from_str(FIXTURE).unwrap();
    let before = targets(&mut doc);
    assert_eq!(before.len(), 8, "the fixture's images: {before:?}");

    let refusals = rewrite_images(&mut doc, &attachments());
    let png = format!("attachments/{PNG}.png");
    let jpg = format!("attachments/{JPG}.jpg");
    assert_eq!(
        targets(&mut doc),
        [png.as_str(), "", "", jpg.as_str(), png.as_str(), "", "", ""]
    );
    let refused: Vec<String> = refusals
        .iter()
        .map(|r| match r {
            Refusal::Image { src } => src.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        refused,
        [
            "https://evil/x.png".to_string(),
            "../../etc/passwd".to_string(),
            "data:image/png;base64,AAAA".to_string(),
            format!("/_/kb/k_1/blobs/{SVG}"),
            format!("/_/kb/k_1/blobs/{PNG}?x=1"),
        ]
    );
    let text = doc.to_string();
    for gone in ["evil", "passwd", "data:image", "/_/kb/", "?x=1"] {
        assert!(!text.contains(gone), "{gone} survived");
    }
}

#[test]
fn a_hash_not_supplied_is_refused_whatever_its_url() {
    let mut doc: Value = serde_json::from_str(FIXTURE).unwrap();
    let only_jpg: Attachments = [(JPG.to_string(), Some("jpg".to_string()))].into();
    let refusals = rewrite_images(&mut doc, &only_jpg);
    assert_eq!(refusals.len(), 7);
}

#[test]
fn the_rest_of_the_tree_is_untouched() {
    let mut doc: Value = serde_json::from_str(FIXTURE).unwrap();
    rewrite_images(&mut doc, &attachments());
    let mut original: Value = serde_json::from_str(FIXTURE).unwrap();
    // Put the original targets back: what remains must be identical.
    let rewritten = targets(&mut doc);
    let mut i = 0;
    visit(&mut original, &mut |img| {
        *image_target(img).unwrap() = Value::String(rewritten[i].clone());
        i += 1;
    });
    assert_eq!(doc, original);
}

#[test]
fn only_printable_formats_are_recognised() {
    assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Some("png"));
    assert_eq!(sniff(b"\xff\xd8\xff\xe0"), Some("jpg"));
    assert_eq!(sniff(b"%PDF-1.7"), Some("pdf"));
    for other in [
        &b"<svg xmlns"[..],
        b"RIFF....WEBP",
        b"\x89PNG",
        b"",
        b"%PDF",
    ] {
        assert_eq!(sniff(other), None, "{other:?}");
    }
}

#[test]
fn a_target_names_a_hash_only_by_its_whole_last_segment() {
    assert_eq!(named_hash(&format!("/a/b/{PNG}")), Some(PNG));
    assert_eq!(named_hash(PNG), Some(PNG));
    for t in [
        format!("/a/{PNG}/"),
        format!("/a/{PNG}.png"),
        format!("/a/x{PNG}"),
        format!("/a/{}", PNG.to_uppercase()),
        String::new(),
    ] {
        assert_eq!(named_hash(&t), None, "{t}");
    }
}
