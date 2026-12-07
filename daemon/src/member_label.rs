//! A member's display label (ADR-018: display only, never authority).
//!
//! A label is what people see in place of a key, so it never holds one. The
//! daemon used to store the principal as the label whenever none was given
//! (a join, an auto-join, a forwarded request, the owner on `kb/share`, a
//! rebind successor), and stored whatever `kb/add_member` was handed. Every session that carries no label of its own already
//! has its fingerprint, or its token's subject, as the label. A read that
//! showed labels (`kb/review.in_force`) then showed the principal: #1198
//! filtered it there, and this module keeps it from being stored at all. An
//! empty label is what `kb/add_member` already stores without one, and the
//! editor shows the short fingerprint in its place (`format_peer`).
//!
//! Labels stored before this change are not rewritten; the review reads keep
//! filtering them with [`shows_no_principal`].
//!
//! @ai-caution: [security] Every daemon write of a member label goes through
//! [`stored`]. A writer that defaults a missing label to the principal puts
//! the key in front of whoever a later read shows labels to.

/// The shapes of a principal that is not a member's own: a key fingerprint
/// in any case, an unbound identity-provider subject, a pre-shared key.
const KEY_SHAPES: [&str; 3] = ["sha256:", "idp-unbound:", "psk:"];

/// Whether `label` may be shown: not blank, not shaped like any principal,
/// and holding none of `principals`.
pub fn shows_no_principal<K: AsRef<str>>(label: &str, principals: &[K]) -> bool {
    let l = label.trim();
    let lower = l.to_lowercase();
    !l.is_empty()
        && !KEY_SHAPES.iter().any(|shape| lower.contains(shape))
        && !principals.iter().any(|k| {
            let k = k.as_ref();
            !k.is_empty() && l.contains(k)
        })
}

/// The label to store for a member whose principals are `principals`: the
/// given label, trimmed, when it may be shown, otherwise empty.
pub fn stored<'a, K: AsRef<str>>(label: Option<&'a str>, principals: &[K]) -> &'a str {
    label
        .filter(|l| shows_no_principal(l, principals))
        .map_or("", str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each kind of session hands the daemon as its label, and what is
    /// stored. Kills: the principal kept, another key kept, a real label lost.
    #[test]
    fn a_stored_label_never_holds_a_key() {
        let p = "SHA256:k2bWm9uQx1aT";
        let idp = "idp:https://idp.example.com#ana";
        for (label, principal, want) in [
            (None, p, ""),
            (Some(p), p, ""),
            (Some("  "), p, ""),
            (Some("ana SHA256:k2bWm9uQx1aT"), p, ""),
            (Some("SHA256:otherKey77"), p, ""),
            (Some(idp), idp, ""),
            (Some("psk:team"), "psk:team", ""),
            (Some("Sha256:OtherKey3x"), p, ""),
            (Some("idp-unbound:https://idp.example.com#bea"), p, ""),
            (Some("psk:otro-equipo"), p, ""),
            (Some("  Ana Pérez \t"), p, "Ana Pérez"),
            (Some("Ana Pérez"), p, "Ana Pérez"),
            (Some("ana"), "", "ana"),
        ] {
            assert_eq!(
                stored(label, &[principal]),
                want,
                "{label:?} for {principal}"
            );
        }
        // A rebind: neither the old key nor the new one.
        assert_eq!(
            stored(Some("SHA256:old"), &["SHA256:new", "SHA256:old"]),
            ""
        );
        assert_eq!(stored(Some("Ana"), &["SHA256:new", "SHA256:old"]), "Ana");
    }
}
