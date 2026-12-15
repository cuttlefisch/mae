//! Binding an identity-provider subject to a member key by proof of possession
//! (ADR-098 Amendment 1, C2), on the OAuth HTTPS listener.
//!
//! 1. `POST /identity/challenge` with an IdP bearer token and
//!    `{"fingerprint": "SHA256:…"}` returns `{challenge_id, challenge,
//!    expires_in}`. `challenge` is a JSON text covering a domain-separation
//!    tag, the token's `iss` and subject, this listener's audience, the
//!    fingerprint claimed, a random nonce (= `challenge_id`) and its expiry.
//! 2. The key holder signs the UTF-8 bytes of `challenge` with the member key
//!    (Ed25519). The program holding the IdP session and the one holding the
//!    key need not be the same.
//! 3. `POST /identity/bind` with a token of the SAME `(iss, sub)` and
//!    `{challenge_id, public_key, signature}` (base64) binds the subject to the
//!    fingerprint as an `agent`, recorded `bound_by = proof`.
//!
//! A self-issued token is refused on both routes (its principal already is a
//! fingerprint). A challenge is single use — removed on its first presentation
//! whatever happens next — in memory only, valid
//! `oauth.identity_challenge_ttl_secs`, and a subject may hold at most
//! `oauth.identity_max_pending_challenges` unused ones. Binding grants no
//! membership: membership stays owner-authored (D4).
//!
//! 4. `POST /identity/unbind` with an IdP token and `{"fingerprint": …}`, the
//!    key the token's own subject is bound to, removes that binding and revokes
//!    the key (ADR-098 Amendment 5), for a person with a second factor within
//!    the operator's window. `GET /identity/binding` reads the token's own
//!    binding.
//!
//! With a second factor configured (`[oauth] second_factor_amr`), the
//! challenge and the bind need one within the window too.
//!
//! @ai-caution: [security] These routes act only on the presenting token's
//! own subject: they ADD its binding after a verified signature, or REMOVE it
//! and revoke its key, which takes authority away and never gives any. An
//! agent cannot unbind: it never holds a person's sign-in with a fresh second
//! factor. Rebinding another subject, unrevoking a key and setting `kind` stay
//! the local CLI's alone (`binding_cli`, principle #16); never add a network
//! form of those.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Method, Request, Response, StatusCode};
use mae_daemon::identity_binding::{is_fingerprint, Actor, BindingError, BindingStore, BoundBy};
use mae_daemon::oauth_self_issue::{Credential, ValidatedPrincipal};
use mae_daemon::review::strength;
use mae_daemon::sign_in::StepUpRule;
use mae_mcp::identity::PublicKey;
use mae_mcp::identity_challenge::challenge_text;
use mae_mcp::protocol::McpError;
use serde_json::{json, Value};

use crate::oauth::{self, kinded_response, Listener};

type HttpResponse = Response<Full<Bytes>>;

pub(crate) const CHALLENGE_PATH: &str = "/identity/challenge";
pub(crate) const BIND_PATH: &str = "/identity/bind";
pub(crate) const UNBIND_PATH: &str = "/identity/unbind";
pub(crate) const BINDING_PATH: &str = "/identity/binding";

pub(crate) fn is_binding_path(path: &str) -> bool {
    [CHALLENGE_PATH, BIND_PATH, UNBIND_PATH, BINDING_PATH].contains(&path)
}

/// One outstanding challenge.
#[derive(Debug, Clone)]
pub(crate) struct Pending {
    pub issuer: String,
    pub subject: String,
    pub audience: String,
    pub fingerprint: String,
    /// The exact text the key holder signs.
    pub text: String,
    valid_until: Instant,
}

/// The routes' state: the in-memory challenge store and its bounds.
pub(crate) struct BindingRoutes {
    entries: Mutex<HashMap<String, Pending>>,
    ttl: Duration,
    max_per_subject: usize,
}

impl BindingRoutes {
    pub(crate) fn new(ttl_secs: u64, max_per_subject: usize) -> Self {
        BindingRoutes {
            entries: Mutex::new(HashMap::new()),
            ttl: Duration::from_secs(ttl_secs),
            max_per_subject,
        }
    }

    /// Mint a challenge, after purging expired ones. `Err` when the subject
    /// already holds its quota of unused challenges.
    pub(crate) fn mint(
        &self,
        vp: &ValidatedPrincipal,
        audience: &str,
        fingerprint: &str,
        now: Instant,
    ) -> Result<(String, Pending), usize> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|_, p| p.valid_until > now);
        let held = entries
            .values()
            .filter(|p| p.issuer == vp.issuer && p.subject == vp.subject)
            .count();
        if held >= self.max_per_subject {
            return Err(self.max_per_subject);
        }
        let mut nonce = [0u8; 32];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce);
        let id = data_encoding::BASE64URL_NOPAD.encode(&nonce);
        let expires_at = unix_now() + self.ttl.as_secs();
        let pending = Pending {
            issuer: vp.issuer.clone(),
            subject: vp.subject.clone(),
            audience: audience.to_string(),
            fingerprint: fingerprint.to_string(),
            // The one wire format, shared with the editor's signer: JSON, so
            // no `iss` or `sub` holding a newline or quote can make one
            // challenge read as another, led by the domain tag.
            text: challenge_text(
                &vp.issuer,
                &vp.subject,
                audience,
                fingerprint,
                &id,
                expires_at,
            ),
            valid_until: now + self.ttl,
        };
        entries.insert(id.clone(), pending.clone());
        Ok((id, pending))
    }

    /// Present a challenge: removed whether or not it is still valid. `None`
    /// for unknown, used and expired alike.
    pub(crate) fn take(&self, id: &str, now: Instant) -> Option<Pending> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let p = entries.remove(id)?;
        (p.valid_until > now).then_some(p)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn refused(error: McpError) -> HttpResponse {
    kinded_response(StatusCode::FORBIDDEN, "access_denied", error)
}

fn bad_param(param: &str, msg: &str) -> HttpResponse {
    kinded_response(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        McpError::invalid_params(param, msg.to_string()),
    )
}

/// `POST /identity/challenge`, the token already validated and resolved.
pub(crate) fn issue_challenge(
    routes: &BindingRoutes,
    vp: &ValidatedPrincipal,
    audience: &str,
    body: &Value,
    now: Instant,
) -> HttpResponse {
    let Some(fp) = body.get("fingerprint").and_then(Value::as_str) else {
        return bad_param("fingerprint", "fingerprint (SHA256:…) is required");
    };
    if !is_fingerprint(fp) {
        return bad_param("fingerprint", "not a member key fingerprint (SHA256:…)");
    }
    match routes.mint(vp, audience, fp, now) {
        Ok((id, pending)) => oauth::json_response(
            StatusCode::OK,
            json!({
                "challenge_id": id,
                "challenge": pending.text,
                "expires_in": routes.ttl.as_secs(),
            }),
        ),
        Err(limit) => kinded_response(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            McpError::too_many_challenges(
                "this subject already holds its quota of unused challenges".to_string(),
                limit,
            ),
        ),
    }
}

/// The three fields of a bind request, decoded.
struct BindRequest {
    challenge_id: String,
    key: PublicKey,
    signature: Vec<u8>,
}

fn parse_bind(body: &Value) -> Result<BindRequest, Box<HttpResponse>> {
    let field = |k: &str| body.get(k).and_then(Value::as_str);
    let challenge_id = field("challenge_id")
        .ok_or_else(|| Box::new(bad_param("challenge_id", "challenge_id is required")))?;
    let key = field("public_key")
        .and_then(|k| PublicKey::from_encoded(k, None))
        .ok_or_else(|| {
            Box::new(bad_param(
                "public_key",
                "public_key must be the base64 of a 32-byte Ed25519 key",
            ))
        })?;
    let signature = field("signature")
        .and_then(|s| data_encoding::BASE64.decode(s.as_bytes()).ok())
        .ok_or_else(|| Box::new(bad_param("signature", "signature must be base64")))?;
    Ok(BindRequest {
        challenge_id: challenge_id.to_string(),
        key,
        signature,
    })
}

/// `POST /identity/bind`, the token already validated and resolved: every
/// check in C2 step 4, then the one-to-one rule. The route runs the same two
/// steps, the store write on the blocking pool ([`record_binding_off_runtime`]).
#[cfg(test)]
pub(crate) fn complete_binding(
    routes: &BindingRoutes,
    store: &BindingStore,
    vp: &ValidatedPrincipal,
    audience: &str,
    body: &Value,
    now: Instant,
) -> HttpResponse {
    match check_proof(routes, vp, audience, body, now) {
        Ok(fp) => record_binding(store, vp, &fp),
        Err(resp) => *resp,
    }
}

/// Every check in C2 step 4: the fingerprint to bind, or the refusal.
fn check_proof(
    routes: &BindingRoutes,
    vp: &ValidatedPrincipal,
    audience: &str,
    body: &Value,
    now: Instant,
) -> Result<String, Box<HttpResponse>> {
    let refuse = |e| Err(Box::new(refused(e)));
    let req = parse_bind(body)?;
    let Some(pending) = routes.take(&req.challenge_id, now) else {
        return refuse(McpError::challenge_invalid(
            "unknown, already used or expired challenge".to_string(),
        ));
    };
    if pending.issuer != vp.issuer || pending.subject != vp.subject {
        return refuse(McpError::challenge_mismatch(
            "this challenge was issued to another subject".to_string(),
        ));
    }
    if pending.audience != audience {
        return refuse(McpError::challenge_mismatch(
            "this challenge was issued for another audience".to_string(),
        ));
    }
    if req.key.fingerprint() != pending.fingerprint {
        return refuse(McpError::proof_invalid(
            "the key is not the one this challenge names".to_string(),
        ));
    }
    if !req.key.verify(pending.text.as_bytes(), &req.signature) {
        return refuse(McpError::proof_invalid(
            "the signature does not verify against the challenge".to_string(),
        ));
    }
    Ok(pending.fingerprint)
}

/// [`record_binding`] on the blocking pool: the write is blocking SQLite behind
/// a mutex, and a CLI writer may hold the file for up to `busy_timeout`. A task
/// that dies answers 503, as a failed write does.
pub(crate) async fn record_binding_off_runtime(
    store: Arc<BindingStore>,
    vp: ValidatedPrincipal,
    fp: String,
) -> HttpResponse {
    tokio::task::spawn_blocking(move || record_binding(&store, &vp, &fp))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!(error = %e, "binding store write task failed");
            unavailable()
        })
}

fn unavailable() -> HttpResponse {
    oauth::json_response(
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"error": "temporarily_unavailable"}),
    )
}

fn record_binding(store: &BindingStore, vp: &ValidatedPrincipal, fp: &str) -> HttpResponse {
    let conflict = |field: &str| {
        kinded_response(
            StatusCode::CONFLICT,
            "conflict",
            McpError::binding_conflict(
                format!("the {field} is already bound; an administrator must unbind it first"),
                field,
            ),
        )
    };
    let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
    // The log's actor: the key whose signature over the challenge was just
    // verified, for the token's own subject (which the entry also names).
    let actor = Actor::Proof {
        principal: fp.to_string(),
    };
    match store.bind(&vp.issuer, &vp.subject, fp, BoundBy::Proof, &actor, now) {
        Ok(()) => oauth::json_response(
            StatusCode::OK,
            json!({"principal": fp, "kind": "agent", "bound_by": BoundBy::Proof.as_str()}),
        ),
        Err(BindingError::SubjectBound) => conflict("subject"),
        Err(BindingError::FingerprintBound) => conflict("fingerprint"),
        Err(BindingError::KeyRevoked) => kinded_response(
            StatusCode::CONFLICT,
            "conflict",
            McpError::key_revoked(crate::oauth::KEY_REVOKED.to_string()),
        ),
        Err(e) => {
            tracing::warn!(error = %e, "binding store write failed");
            unavailable()
        }
    }
}

/// The operator's step-up rule, as the review acts read it.
fn step_up(listener: &Listener) -> StepUpRule {
    listener
        .doc_store
        .as_ref()
        .map(|d| d.step_up_rule())
        .unwrap_or_default()
}

/// A refusal of E8's checks, as the review acts give it: `403`, its kind and
/// extra fields flattened into the body.
fn step_up_refused(e: McpError) -> HttpResponse {
    kinded_response(StatusCode::FORBIDDEN, "insufficient_user_authentication", e)
}

/// The challenge and the bind: a second factor within the operator's window
/// whenever the daemon accepts one at all; nothing otherwise.
fn binding_step_up(vp: &ValidatedPrincipal, op: &StepUpRule) -> Result<(), Box<HttpResponse>> {
    if strength::accepted_any(op) {
        let Some(sign_in) = vp.sign_in.as_ref() else {
            return Err(Box::new(step_up_refused(McpError::mfa_required(
                "sign in with a second factor to bind a key".into(),
                op.rule.amr.clone(),
            ))));
        };
        strength::fresh_factor(sign_in, op, op.max_age_secs, unix_now())
            .map_err(|e| Box::new(step_up_refused(e)))?;
    }
    Ok(())
}

/// The token's own binding, as `GET /identity/binding` and the unbind's
/// refusals name it: `409 identity_not_bound` when there is none.
fn not_bound() -> HttpResponse {
    kinded_response(
        StatusCode::CONFLICT,
        "conflict",
        McpError::identity_not_bound(
            "this identity-provider subject is not bound to a member key".into(),
        ),
    )
}

/// `GET /identity/binding`: the binding of the token's own subject.
async fn own_binding(listener: &Listener, vp: &ValidatedPrincipal) -> HttpResponse {
    let Some(store) = listener.bindings.clone() else {
        return unavailable();
    };
    let (iss, sub) = (vp.issuer.clone(), vp.subject.clone());
    match tokio::task::spawn_blocking(move || store.lookup(&iss, &sub)).await {
        Ok(Ok(Some(b))) => oauth::json_response(
            StatusCode::OK,
            json!({"fingerprint": b.fingerprint, "bound_at": b.bound_at,
                   "bound_by": b.bound_by.as_str()}),
        ),
        Ok(Ok(None)) => not_bound(),
        _ => unavailable(),
    }
}

/// `POST /identity/unbind`: the token's own subject removes its binding to
/// `body.fingerprint` and revokes that key (ADR-098 Amendment 5). The caller
/// is a person with a second factor within the operator's window (E8's four
/// checks); the binding is removed only if it is still that key.
async fn unbind_own(listener: &Listener, vp: ValidatedPrincipal, body: &Value) -> HttpResponse {
    let Some(fp) = body.get("fingerprint").and_then(Value::as_str) else {
        return bad_param("fingerprint", "fingerprint (SHA256:…) is required");
    };
    if !is_fingerprint(fp) {
        return bad_param("fingerprint", "not a member key fingerprint (SHA256:…)");
    }
    if vp.credential != Credential::IdpBound {
        return not_bound();
    }
    let mismatch = || {
        kinded_response(
            StatusCode::CONFLICT,
            "conflict",
            McpError::binding_conflict(
                "this subject is not bound to that key".into(),
                "fingerprint",
            ),
        )
    };
    if vp.principal != fp {
        return mismatch();
    }
    let op = step_up(listener);
    let satisfied = match strength::check(&vp, &op, op.max_age_secs, unix_now()) {
        Ok(s) => s,
        Err(e) => return step_up_refused(e),
    };
    let Some(store) = listener.bindings.clone() else {
        return unavailable();
    };
    let actor = Actor::Holder {
        principal: fp.to_string(),
        command: format!(
            "POST {UNBIND_PATH} amr={} auth_time={}",
            satisfied.amr.join(","),
            satisfied.auth_time
        ),
    };
    let fp = fp.to_string();
    let now = i64::try_from(unix_now()).unwrap_or(i64::MAX);
    let (iss, sub) = (vp.issuer.clone(), vp.subject.clone());
    let done =
        tokio::task::spawn_blocking(move || store.unbind_own(&iss, &sub, &fp, &actor, now)).await;
    match done {
        Ok(Ok(b)) => oauth::json_response(
            StatusCode::OK,
            json!({"unbound": b.fingerprint, "issuer": b.issuer, "subject": b.subject,
                   "revoked": true}),
        ),
        Ok(Err(BindingError::NotFound)) => mismatch(),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "binding store write failed");
            unavailable()
        }
        Err(e) => {
            tracing::warn!(error = %e, "binding store write task failed");
            unavailable()
        }
    }
}

/// Every route: an IdP bearer token; `GET` for the binding, `POST` with a
/// JSON body for the rest.
pub(crate) async fn handle(
    req: Request<Incoming>,
    listener: &Listener,
    routes: &BindingRoutes,
) -> HttpResponse {
    let want = match req.uri().path() {
        BINDING_PATH => Method::GET,
        _ => Method::POST,
    };
    if req.method() != want {
        return oauth::json_response(
            StatusCode::METHOD_NOT_ALLOWED,
            json!({"error": "method_not_allowed", "error_description": format!("{want} only")}),
        );
    }
    let Some(token) = oauth::extract_bearer_token(&req).map(str::to_string) else {
        return oauth::unauthorized(&listener.config, "missing bearer token");
    };
    let vp = match oauth::authenticate(&token, listener).await {
        Ok(vp) => vp,
        Err(resp) => return *resp,
    };
    if vp.credential == Credential::SelfIssued {
        return refused(McpError::issuer_not_supported(
            "binding needs an identity-provider token; a self-issued token's principal \
             already is a fingerprint"
                .to_string(),
        ));
    }
    let path = req.uri().path().to_string();
    if path == BINDING_PATH {
        return own_binding(listener, &vp).await;
    }
    if path != UNBIND_PATH {
        if let Err(resp) = binding_step_up(&vp, &step_up(listener)) {
            return *resp;
        }
    }
    let bytes = match oauth::read_limited_body(req, &listener.config).await {
        Ok(b) => b,
        Err(resp) => return *resp,
    };
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let audience = &listener.config.canonical_resource_uri;
    let now = Instant::now();
    match (path.as_str(), listener.bindings.as_ref()) {
        (UNBIND_PATH, _) => unbind_own(listener, vp, &body).await,
        (CHALLENGE_PATH, _) => issue_challenge(routes, &vp, audience, &body, now),
        (_, Some(store)) => match check_proof(routes, &vp, audience, &body, now) {
            Ok(fp) => {
                // ADR-120 D1: a binding proof is a sign-in the daemon performs;
                // recorded only if the binding is then written (an `ok` answer).
                crate::oauth_activity::binding_proved();
                record_binding_off_runtime(Arc::clone(store), vp, fp).await
            }
            Err(resp) => *resp,
        },
        (_, None) => unavailable(),
    }
}

#[cfg(test)]
#[path = "oauth_binding_tests.rs"]
mod oauth_binding_tests;
