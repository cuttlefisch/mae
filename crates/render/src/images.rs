//! Images reach TeX only as the revision's own attachments (ADR-126 D1).
//!
//! pandoc copies an `<img>` source into `\includegraphics` verbatim, so a
//! remote URL or `../../etc/passwd` would reach the engine as written
//! (measured with pandoc 3.7). The rewrite therefore happens on pandoc's own
//! document tree, between reading the HTML and writing LaTeX: every `Image`
//! target is replaced by a path this crate builds, or the document is
//! refused. Nothing of the source's target survives into the LaTeX.
//!
//! A target names an attachment by its last path segment, the attachment's
//! SHA-256; what comes before it (the URL form a client uses) does not
//! matter, since it is never used.

use serde_json::Value;

use crate::pins::{is_sha256, Attachments};
use crate::Refusal;

/// The job subdirectory attachments are placed in, as `<sha>.<ext>`.
pub const ATTACHMENTS_DIR: &str = "attachments";

/// The image formats xelatex prints, by their first bytes. Anything else
/// (SVG, WebP, …) is not printable as is and is refused where it is used.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'%', b'P', b'D', b'F', b'-', ..] => Some("pdf"),
        _ => None,
    }
}

/// The attachment a target names, if any: its last `/`-separated segment
/// is a SHA-256, with no query or fragment.
fn named_hash(target: &str) -> Option<&str> {
    let last = target.rsplit('/').next()?;
    is_sha256(last).then_some(last)
}

/// Rewrites every `Image` in a pandoc JSON document to its attachment's
/// file in the job, given each attachment's printable extension (`None` for
/// one that is not a printable image). Returns the refusals: each target
/// that names no supplied attachment, or one that is not printable. A
/// refused image's target is still replaced, with an empty one, so nothing
/// of it reaches TeX even if a caller ignored the refusal.
pub fn rewrite_images(doc: &mut Value, attachments: &Attachments) -> Vec<Refusal> {
    let mut refusals = Vec::new();
    visit(doc, &mut |image| {
        let Some(target) = image_target(image) else {
            return;
        };
        let src = target.as_str().unwrap_or("").to_string();
        let ext = named_hash(&src).and_then(|h| attachments.get(h).map(|ext| (h, ext.as_deref())));
        *target = match ext {
            Some((hash, Some(ext))) => Value::String(format!("{ATTACHMENTS_DIR}/{hash}.{ext}")),
            _ => {
                refusals.push(Refusal::Image { src });
                Value::String(String::new())
            }
        };
    });
    refusals
}

/// pandoc's `Image`: `{"t": "Image", "c": [attr, alt, [target, title]]}`.
fn image_target(node: &mut Value) -> Option<&mut Value> {
    node.get_mut("c")?.get_mut(2)?.get_mut(0)
}

fn visit(v: &mut Value, f: &mut impl FnMut(&mut Value)) {
    match v {
        Value::Object(map) => {
            if map.get("t").and_then(Value::as_str) == Some("Image") {
                f(v);
                // An image's alt text can hold no image, but walk it anyway:
                // the tree's shape is pandoc's, not ours to assume.
                if let Some(c) = v.get_mut("c") {
                    visit(c, f);
                }
                return;
            }
            for child in map.values_mut() {
                visit(child, f);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| visit(i, f)),
        _ => {}
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
