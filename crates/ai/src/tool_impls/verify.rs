//! `verify_run`: decide a catalogue of requirements against a snapshot of a
//! system model (ADR-123). Pure: JSON text in, the report out, no editor
//! state and no I/O.

/// Run `mae_verify` on the call's `snapshot`, `catalogue` and optional
/// `level`.
pub fn execute_verify_run(args: &serde_json::Value) -> Result<String, String> {
    let snapshot = args
        .get("snapshot")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'snapshot' argument (JSON text)")?;
    let catalogue = args
        .get("catalogue")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'catalogue' argument (JSON text)")?;
    let level = args.get("level").and_then(|v| v.as_str());
    mae_verify::api::run_json(snapshot, catalogue, level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SNAP: &str = r#"{"format":"maeverify/1","instant":10,
      "schema":{"kinds":{"host":{"attrs":{"mfa":"bool"}}}},
      "objects":[{"id":"h1","kind":"host","attrs":{"mfa":true}}]}"#;

    #[test]
    fn an_open_kind_is_unknown_and_a_bad_input_is_an_error() {
        let cat = r#"{"format":"maeverify-catalogue/1","max_closure_age":5,
          "requirements":[{"id":"all","formula":"(forall (h host) (= (attr h mfa) #t))"}]}"#;
        let out = execute_verify_run(&json!({"snapshot": SNAP, "catalogue": cat})).unwrap();
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        // host is not closed: one host with mfa is not "every host".
        assert_eq!(report["results"][0]["verdict"], "unknown");
        assert!(execute_verify_run(&json!({"snapshot": SNAP})).is_err());
        assert!(execute_verify_run(&json!({"snapshot": SNAP, "catalogue": "{}"})).is_err());
    }
}
