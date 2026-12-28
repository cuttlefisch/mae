//! OAuth 2.1 resource-server bearer-token validation (ADR-052).
//!
//! `mae-daemon` acts purely as an OAuth 2.1 **resource server**: it never
//! issues tokens, never runs an authorization-code+PKCE flow (that's the
//! configured external authorization server's job, per the MCP
//! authorization spec — PKCE is a client<->AS concern this module has no
//! visibility into and cannot meaningfully test), and never stores a
//! revocation list. It validates a bearer token presented on each request
//! against a cached JWKS (JSON Web Key Set) fetched from the configured AS,
//! per RFC 9728 (Protected Resource Metadata) discovery and RFC 8707
//! (Resource Indicators — audience binding, the confused-deputy defense).
//!
//! The cryptographic primitive (JWT decode + signature verification) comes
//! from `jsonwebtoken`, a well-established crate — not reinvented here. What
//! *is* hand-rolled, deliberately (ADR-052's evaluated decision over
//! `rmcp-server-kit`), is the surrounding protocol-shaped scaffolding: JWKS
//! fetch/cache, audience/expiry enforcement, and mapping a validated token
//! onto a principal that feeds the existing `kb_access` chokepoint
//! (ADR-018) — never a parallel authorization system.

use std::sync::RwLock;
use std::time::{Duration, Instant};

use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use mae_daemon::oauth_self_issue;
pub use mae_daemon::oauth_self_issue::{TokenValidationError, ValidatedPrincipal};
use serde::Deserialize;

/// Resource-server identity and mapping configuration (the `[oauth]` section
/// of `daemon.toml`).
#[derive(Debug, Clone)]
pub struct ResourceServerConfig {
    /// This server's own canonical URI (RFC 8707's `resource` parameter,
    /// RFC 9728's protected-resource identifier) — the audience every valid
    /// token presented here MUST include. Config-driven (principle #7),
    /// never inferred from the request, so a token can't be revalidated
    /// against whatever host header a client happened to send.
    pub canonical_resource_uri: String,
    /// Which claim of an EXTERNAL token identifies its subject within its
    /// issuer: with `iss`, the key of the binding table (ADR-098 D3). Since
    /// ADR-098 Amendment 1 (C1) its value never becomes the principal fed to
    /// `kb_access`: an external token reaches a member fingerprint only
    /// through a binding. Default `sub`, the ADR's `(iss, sub)`.
    pub principal_claim: String,
    /// ADR-098 D4: the claim an external token lists its groups in.
    pub groups_claim: String,
    /// ADR-098 D4: an external token carrying ANY ONE of these groups in
    /// `groups_claim` is admitted; checked on every request before the binding
    /// is looked up. Empty: no group gate.
    pub allowed_groups: Vec<String>,
    /// ADR-098 C3 as amended 2026-12-14: a bound sign-in is a person when its
    /// token carries one of these groups. Empty: the binding's flag decides.
    pub person_groups: std::sync::Arc<[String]>,
    /// URL to fetch the external issuer's JWKS from. Empty means there is no
    /// external issuer (ADR-111 P1): only self-issued tokens can validate, and
    /// no JWKS client is built at all.
    pub jwks_url: String,
    /// A PEM bundle the JWKS fetch trusts instead of the system's roots.
    pub jwks_ca_file: Option<std::path::PathBuf>,
    /// The authorization server's issuer, checked against the token's `iss`
    /// claim. `None` skips issuer validation (not recommended, but some
    /// deployments' AS metadata omits a stable issuer during evaluation).
    pub issuer: Option<String>,
    /// ADR-053/Phase G (#382): whether `kb/query.*` is reachable at all —
    /// independently toggleable from the listener being up (see
    /// `config::OAuthConfig::kb_query_enabled`'s doc comment).
    pub kb_query_enabled: bool,
    /// `config::OAuthConfig::site_enabled`: the live KB site's routes.
    pub site_enabled: bool,
    /// `config::OAuthConfig::site_locale`.
    pub site_locale: String,
    /// `config::OAuthConfig::site_hidden_namespaces`.
    pub site_hidden_namespaces: Vec<String>,
    /// `config::OAuthConfig::site_home`.
    pub site_home: std::collections::BTreeMap<String, String>,
    /// `config::OAuthConfig::site_title`.
    pub site_title: std::collections::BTreeMap<String, String>,
    /// `config::OAuthConfig::site_components`, loaded at startup.
    pub site_components: std::sync::Arc<mae_daemon::site_components::SiteComponents>,
    /// Cap on the raw size of an incoming request body, enforced before it's
    /// read into memory, regardless of `kb_query_enabled`. See
    /// `config::OAuthConfig::max_request_body_bytes`'s doc comment.
    pub max_request_body_bytes: usize,
    /// Cap on a single `kb/query.get` response's node-body size, bytes
    /// (unencrypted KBs only). See `config::OAuthConfig`'s doc comment.
    pub kb_query_max_body_bytes: usize,
    /// Cap on how many nodes a single `kb/query.search`/`kb/query.graph`
    /// call materializes and scans. See `config::OAuthConfig`'s doc comment.
    pub kb_query_max_scan_nodes: usize,
    /// Cap on the number of results a single `kb/query.search` call returns.
    pub kb_query_max_search_results: usize,
    /// Most nodes one `kb/query.search` examines. See `config::OAuthConfig`.
    pub kb_query_search_max_nodes: usize,
    pub kb_query_max_model_nodes: usize,
    pub kb_query_max_model_ports: usize,
    /// ADR-098, for ADR-113 B7: the `amr`/`acr` values the operator counts as
    /// a second factor. Empty (the default): none does. The bare probe reports
    /// whether the caller's sign-in meets it.
    pub second_factor: mae_daemon::sign_in::SecondFactorRule,
}

/// A single JSON Web Key, the subset of RFC 7517 fields this module uses
/// (RSA keys only — the algorithm every mainstream external IdP's JWKS
/// endpoint publishes by default; EC/OKP support can be added if a real
/// deployment needs it, not speculatively).
#[derive(Debug, Clone, Deserialize)]
struct Jwk {
    kid: String,
    n: String,
    e: String,
}

#[derive(Debug, Clone, Deserialize)]
struct JwksResponse {
    keys: Vec<Jwk>,
}

/// Validate a bearer token against an already-fetched JWKS. Pure (no I/O,
/// no clock skew allowance beyond `jsonwebtoken`'s own small default) and
/// therefore directly unit-testable against locally-generated RSA
/// keypairs — see the adversarial tests below.
pub fn validate_bearer_token(
    token: &str,
    jwks: &[JwkOwned],
    config: &ResourceServerConfig,
) -> Result<ValidatedPrincipal, TokenValidationError> {
    let header = decode_header(token).map_err(|_| TokenValidationError::Malformed)?;
    let kid = header.kid.ok_or(TokenValidationError::Malformed)?;
    let jwk = jwks
        .iter()
        .find(|k| k.kid == kid)
        .ok_or(TokenValidationError::UnknownKey)?;

    let decoding_key = DecodingKey::from_rsa_components(&jwk.n, &jwk.e)
        .map_err(|_| TokenValidationError::Malformed)?;

    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(std::slice::from_ref(&config.canonical_resource_uri));
    // `aud` must be PRESENT, not just right when present: jsonwebtoken checks the
    // audience only of a token that carries one, so without this a token the IdP
    // minted for any other client (no `aud`) was accepted here — the confused
    // deputy RFC 8707 / ADR-052 exist to stop. An array `aud` still passes when it
    // CONTAINS this resource (RFC 7519 §4.1.3).
    validation.set_required_spec_claims(&["exp", "aud"]);
    if let Some(ref issuer) = config.issuer {
        validation.set_issuer(std::slice::from_ref(issuer));
    }
    validation.validate_exp = true;
    // Stated, not inherited: `SignIn::fresh_within` tolerates the same skew.
    validation.leeway = mae_daemon::sign_in::JWT_CLOCK_LEEWAY_SECS;

    let token_data =
        decode::<serde_json::Value>(token, &decoding_key, &validation).map_err(|e| {
            match e.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature => TokenValidationError::Expired,
                jsonwebtoken::errors::ErrorKind::InvalidAudience => {
                    TokenValidationError::WrongAudience
                }
                // No audience at all is not this resource's audience.
                jsonwebtoken::errors::ErrorKind::MissingRequiredClaim(c) if c == "aud" => {
                    TokenValidationError::WrongAudience
                }
                jsonwebtoken::errors::ErrorKind::InvalidIssuer => TokenValidationError::WrongIssuer,
                jsonwebtoken::errors::ErrorKind::InvalidSignature => {
                    TokenValidationError::InvalidSignature
                }
                _ => TokenValidationError::Malformed,
            }
        })?;

    let claims = token_data.claims;
    let subject = claims
        .get(&config.principal_claim)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or(TokenValidationError::MissingPrincipalClaim)?
        .to_string();
    check_allowed_groups(&claims, config)?;
    // C1: the claim is the SUBJECT, never the principal. Until a binding
    // resolves it (`identity_binding::resolve`), it is a member of nothing.
    let mut vp = oauth_self_issue::validated_from_claims(
        &claims,
        String::new(),
        oauth_self_issue::Credential::IdpUnbound,
    );
    vp.subject = subject;
    vp.sign_in = Some(mae_daemon::sign_in::SignIn::from_claims(
        &claims,
        &config.groups_claim,
    ));
    // `(iss, sub)` keys the binding table, and an absent or non-string `iss`
    // reads as "" — one issuer every such token would share. Checked here
    // because `config.issuer = None` skips the library's issuer validation.
    if vp.issuer.is_empty() {
        return Err(TokenValidationError::WrongIssuer);
    }
    vp.principal = oauth_self_issue::unbound_principal(&vp.issuer, &vp.subject);
    Ok(vp)
}

/// ADR-098 D4's session gate: the token's `groups_claim` (a string array, or a
/// single string) must hold at least one configured group, matched exactly.
/// Nothing configured, no gate.
fn check_allowed_groups(
    claims: &serde_json::Value,
    config: &ResourceServerConfig,
) -> Result<(), TokenValidationError> {
    if config.allowed_groups.is_empty() {
        return Ok(());
    }
    let held = mae_daemon::sign_in::groups_from_claims(claims, &config.groups_claim);
    let admitted = config.allowed_groups.iter().any(|g| held.contains(g));
    if !admitted {
        return Err(TokenValidationError::NotInAllowedGroup);
    }
    Ok(())
}

/// An owned, module-internal copy of the fields `validate_bearer_token`
/// needs from a JWK — decoupled from `Jwk`'s `Deserialize` derive so tests
/// can construct one directly without round-tripping through JSON.
#[derive(Debug, Clone)]
pub struct JwkOwned {
    pub kid: String,
    pub n: String,
    pub e: String,
}

impl From<&Jwk> for JwkOwned {
    fn from(jwk: &Jwk) -> Self {
        JwkOwned {
            kid: jwk.kid.clone(),
            n: jwk.n.clone(),
            e: jwk.e.clone(),
        }
    }
}

/// TTL for a cached JWKS before it's re-fetched. Short enough that a real
/// key rotation on the AS side is picked up promptly (bounding the window
/// during which a rotated-out key's tokens are still accepted -- this
/// module's practical equivalent of revocation latency); long enough that
/// every request doesn't round-trip to the AS.
const JWKS_CACHE_TTL: Duration = Duration::from_secs(300);

/// Fetches and caches a JWKS from the configured URL, refreshing on TTL
/// expiry. A cache-miss-on-unknown-`kid` refresh (not implemented here,
/// left as a documented follow-up) would shorten the rotation window
/// further at the cost of an extra fetch per genuinely-unknown key; TTL-only
/// is the simpler, still-correct starting point.
pub struct JwksCache {
    url: String,
    client: reqwest::Client,
    state: RwLock<Option<(Vec<JwkOwned>, Instant)>>,
}

impl JwksCache {
    /// The JWKS client for `url`. With `ca_file`, the fetch trusts ONLY the
    /// PEM roots in that file, so it works where the system has none (a
    /// minimal container image). Without it, it uses the platform's roots.
    ///
    /// `Err` instead of a panic: `reqwest::Client::new()` panics when the TLS
    /// backend cannot load any root, which took the whole daemon down at
    /// startup in an image without CA certificates. The caller reports the
    /// error and leaves the listener off, like every other misconfiguration.
    pub fn new(url: String, ca_file: Option<&std::path::Path>) -> Result<Self, String> {
        let mut builder = reqwest::Client::builder();
        if let Some(path) = ca_file {
            let pem = std::fs::read(path).map_err(|e| {
                format!("oauth.jwks_ca_file {}: cannot read it: {e}", path.display())
            })?;
            let roots = reqwest::Certificate::from_pem_bundle(&pem).map_err(|e| {
                format!(
                    "oauth.jwks_ca_file {}: not a PEM certificate bundle: {e}",
                    path.display()
                )
            })?;
            if roots.is_empty() {
                return Err(format!(
                    "oauth.jwks_ca_file {}: holds no certificate",
                    path.display()
                ));
            }
            builder = builder.tls_certs_only(roots);
        }
        let client = builder.build().map_err(|e| match ca_file {
            Some(path) => format!(
                "oauth.jwks_ca_file {}: not usable as CA certificates for oauth.jwks_url {url} \
                 ({e})",
                path.display()
            ),
            None => format!(
                "oauth.jwks_url {url}: cannot build the HTTPS client that fetches it ({e}); \
                 the system has no usable CA certificates: install them, or name a PEM file \
                 in oauth.jwks_ca_file"
            ),
        })?;
        Ok(JwksCache {
            url,
            client,
            state: RwLock::new(None),
        })
    }

    /// A cache already holding `keys`, fetched now: tests that validate
    /// identity-provider tokens without a JWKS server.
    #[cfg(test)]
    pub(crate) fn preloaded(keys: Vec<JwkOwned>) -> Self {
        let cache = JwksCache::new("http://127.0.0.1:9/unused".into(), None)
            .expect("a client without a CA file builds");
        *cache.state.write().unwrap() = Some((keys, Instant::now()));
        cache
    }

    /// Returns the cached JWKS if still fresh, otherwise fetches a new one.
    pub async fn get(&self) -> Result<Vec<JwkOwned>, reqwest::Error> {
        if let Some((keys, fetched_at)) = self.state.read().unwrap().clone() {
            if fetched_at.elapsed() < JWKS_CACHE_TTL {
                return Ok(keys);
            }
        }
        let response: JwksResponse = self.client.get(&self.url).send().await?.json().await?;
        let keys: Vec<JwkOwned> = response.keys.iter().map(JwkOwned::from).collect();
        *self.state.write().unwrap() = Some((keys.clone(), Instant::now()));
        Ok(keys)
    }
}

/// RFC 9728 Protected Resource Metadata document, served at
/// `/.well-known/oauth-protected-resource`.
pub fn protected_resource_metadata(config: &ResourceServerConfig) -> serde_json::Value {
    serde_json::json!({
        "resource": config.canonical_resource_uri,
        "authorization_servers": config.issuer.as_ref().map(|i| vec![i.clone()]).unwrap_or_default(),
    })
}

/// The `WWW-Authenticate` header value for a 401 response, pointing the
/// client at the Protected Resource Metadata document per RFC 9728 §5.1.
pub fn www_authenticate_header(config: &ResourceServerConfig) -> String {
    format!(
        r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource""#,
        config.canonical_resource_uri.trim_end_matches('/')
    )
}

// ---------------------------------------------------------------------------
// HTTPS listener
// ---------------------------------------------------------------------------

use std::path::Path;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use mae_daemon::collab_handler;
use mae_daemon::doc_store::DocStore;

use crate::conn_limit::{ConnGuard, ConnLimiter};

/// Build the listener's rustls server config around a certificate that follows
/// its files on disk (`oauth_tls::ReloadingCertResolver`, ADR-111 P1), so a
/// renewed certificate is presented without a restart. The INITIAL pair must
/// load; a later bad write keeps the previous certificate in service.
fn load_tls_config(cert_path: &Path, key_path: &Path) -> Result<rustls::ServerConfig, String> {
    // Explicit `ring` provider (matching shared/mcp/src/tls.rs's identical
    // pattern) rather than the ambiguous default builder: both `ring` (this
    // crate's own rustls feature) and `aws-lc-rs` (transitively, via
    // reqwest's rustls feature) are present in the dependency tree, so
    // rustls cannot auto-select a process-level default -- it hard-errors
    // rather than silently guessing, and `builder_with_provider` sidesteps
    // needing a global `CryptoProvider::install_default()` call at all.
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let resolver =
        crate::oauth_tls::ReloadingCertResolver::new(cert_path, key_path, provider.clone())?;
    Ok(rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("configuring TLS protocol versions: {e}"))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(resolver)))
}

/// Extract a bearer token from an `Authorization: Bearer <token>` header.
pub(crate) fn extract_bearer_token(req: &Request<Incoming>) -> Option<&str> {
    req.headers()
        .get(hyper::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// Apply the no-caching headers every response from this listener needs.
///
/// @ai-caution: [security] EVERY response builder in this module must go
/// through here (audit #588.3). One deliberate exception, ADR-115 D3: a blob
/// (`oauth_blobs`) is served `private, max-age=31536000, immutable`, since its
/// address is its content and it is fetched by KB and hash, never by name; a
/// refusal on those routes still goes through here. This listener serves bearer-token-authenticated
/// KB content (`kb/query.*` responses and the live site's pages), and without
/// `no-store` a browser writes it to its on-disk cache and an intermediary
/// proxy may retain it. `no-store` is
/// mandated for token-bearing responses by RFC 6749 §5.1, which OAuth 2.1
/// carries forward; `Pragma: no-cache` covers HTTP/1.0 intermediaries.
pub(crate) fn with_no_store(
    builder: hyper::http::response::Builder,
) -> hyper::http::response::Builder {
    builder
        .header(hyper::header::CACHE_CONTROL, "no-store")
        .header(hyper::header::PRAGMA, "no-cache")
}

pub(crate) fn json_response(status: StatusCode, body: serde_json::Value) -> Response<Full<Bytes>> {
    // ADR-120 D2: a refusal's kind, as its body names it, for the activity
    // record (an extension, never sent).
    let refusal = (!status.is_success())
        .then(|| {
            body.get("kind")
                .or_else(|| body.get("error"))
                .and_then(|k| k.as_str())
                .map(str::to_string)
        })
        .flatten();
    let mut resp = with_no_store(
        Response::builder()
            .status(status)
            .header(hyper::header::CONTENT_TYPE, "application/json"),
    )
    .body(Full::new(Bytes::from(body.to_string())))
    .expect("building a response from a fixed status/body never fails");
    if let Some(kind) = refusal {
        resp.extensions_mut()
            .insert(crate::oauth_activity::RefusalKind(kind));
    }
    resp
}

pub(crate) fn unauthorized(config: &ResourceServerConfig, reason: &str) -> Response<Full<Bytes>> {
    let mut resp = json_response(
        StatusCode::UNAUTHORIZED,
        serde_json::json!({"error": "invalid_token", "error_description": reason}),
    );
    resp.headers_mut().insert(
        hyper::header::WWW_AUTHENTICATE,
        www_authenticate_header(config)
            .parse()
            .expect("header value is a plain formatted string, always valid"),
    );
    resp
}

/// Which branch of the listener a request takes, decided once from its
/// method and path: [`dispatch`] serves it, and the activity record classes
/// it (ADR-120 D1) from the same decision, so the two cannot disagree.
///
/// The unauthenticated surface, in full: the PRM document, `GET /api/health`,
/// and the site's static assets. ADR-073's view, once served here too, is
/// retired (ADR-119 Amendment 2 B4).
///
/// @ai-caution: [security] Everything [`Route::Prm`], [`Route::Health`] and
/// [`Route::SiteAsset`] return is served to ANY caller that can reach the
/// port. Nothing added there may carry KB content, a credential, or anything
/// that identifies this daemon (version, fingerprint, KB names) --
/// `health_opens_nothing_else` pins that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    /// `/.well-known/oauth-protected-resource`.
    Prm,
    /// The platform health contract (ADR-111 P1, ADR-120 D13): status only.
    /// Exactly one path and only the read methods -- a POST there falls
    /// through to authentication like any other request, so a KB query aimed
    /// at the health path cannot ride its exemption.
    Health,
    /// ADR-119 L1a: the site's static assets are public (no KB content, and a
    /// `<link>` cannot carry a bearer token), served only when the site is on.
    SiteAsset,
    /// ADR-115: a KB's blob routes, when enabled.
    Blob,
    /// A blob path on a daemon whose attachments are off: one fixed refusal,
    /// its body never read (#1029), never someone else's answer.
    BlobsOff,
    /// ADR-099: `/ws` and `/ws/ticket`, only when `ws_enabled`; otherwise
    /// they are ordinary paths and fall through to the authenticated default.
    Ws,
    /// ADR-098 Amendment 1, C2: the proof-of-possession routes, only when
    /// `identity_binding_enabled`.
    Binding,
    /// Everything else: the live site's pages and JSON-RPC, authenticated.
    Authenticated,
}

impl Route {
    pub(crate) fn of(req: &Request<Incoming>, listener: &Listener) -> Route {
        let path = req.uri().path();
        if crate::oauth_blobs::blob_path(path).is_some() {
            return match listener.blobs {
                Some(_) => Route::Blob,
                None => Route::BlobsOff,
            };
        }
        if path == "/.well-known/oauth-protected-resource" {
            return Route::Prm;
        }
        if path == "/api/health"
            && matches!(*req.method(), hyper::Method::GET | hyper::Method::HEAD)
        {
            return Route::Health;
        }
        if listener.config.site_enabled && path.starts_with(mae_site::assets::PREFIX) {
            return Route::SiteAsset;
        }
        if crate::ws::is_ws_path(path) && listener.ws.is_some() {
            return Route::Ws;
        }
        if listener.binding_routes.is_some() && crate::oauth_binding::is_binding_path(path) {
            return Route::Binding;
        }
        Route::Authenticated
    }
}

/// Validate `token` against whichever population it claims membership in:
/// this daemon's own self-issued tokens (ADR-067 D3), or the external issuer's
/// JWKS -- which exists only when `jwks_url` is configured (ADR-111 P1). An
/// external token's principal is then resolved through the binding table
/// (ADR-098 Amendment 1, C1). `Err` is the complete response to send.
pub(crate) async fn authenticate(
    token: &str,
    listener: &Listener,
) -> Result<ValidatedPrincipal, Box<Response<Full<Bytes>>>> {
    resolve_token(token, listener)
        .await
        .map_err(|f| f.into_response(&listener.config))
}

/// [`authenticate`], with the failure still typed, for a caller that answers
/// it other than as an HTTP response: the sync socket's `session/renew`
/// (ADR-099 Amendment 2, E2) re-resolves the binding here.
pub(crate) async fn resolve_token(
    token: &str,
    listener: &Listener,
) -> Result<ValidatedPrincipal, AuthFailure> {
    let vp = validate_token(
        token,
        &listener.config,
        listener.jwks.as_ref(),
        listener.self_issue.as_ref(),
    )
    .await?;
    let resolved = mae_daemon::identity_binding::resolve_off_runtime(
        vp,
        listener.bindings.clone(),
        listener.config.person_groups.clone(),
    )
    .await;
    let vp = resolved.map_err(|e| {
        // Fail closed: a binding that cannot be read is not "unbound" (that
        // would silently demote a member), and never "bound".
        tracing::warn!(error = %e, "binding table unreadable");
        AuthFailure::Unavailable
    })?;
    refuse_revoked(&vp, listener.bindings.clone()).await?;
    // ADR-120 D4: the principal, its session and its sign-in, for the record.
    crate::oauth_activity::established(&vp, token, listener);
    Ok(vp)
}

/// ADR-098 Amendment 5: a token whose principal is a revoked key (a
/// self-issued token for it, or a binding to it) is refused, and so is one
/// whose key cannot be checked. A typed unbound subject has no key.
pub(crate) async fn refuse_revoked(
    vp: &ValidatedPrincipal,
    bindings: Option<std::sync::Arc<mae_daemon::identity_binding::BindingStore>>,
) -> Result<(), AuthFailure> {
    use oauth_self_issue::Credential;
    let keyed = matches!(vp.credential, Credential::SelfIssued | Credential::IdpBound);
    let (true, Some(store)) = (keyed, bindings) else {
        return Ok(());
    };
    let fp = vp.principal.clone();
    // Blocking SQLite behind a mutex, off the runtime, as the binding lookup.
    match tokio::task::spawn_blocking(move || store.is_revoked(&fp)).await {
        Ok(Ok(false)) => Ok(()),
        Ok(Ok(true)) => Err(AuthFailure::KeyRevoked),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "revoked keys unreadable");
            Err(AuthFailure::Unavailable)
        }
        Err(e) => {
            tracing::warn!(error = %e, "revoked-key check task failed");
            Err(AuthFailure::Unavailable)
        }
    }
}

/// Why a bearer token did not authenticate, before a transport renders it:
/// the HTTP routes as a response ([`AuthFailure::into_response`]), the sync
/// socket's renewal as a JSON-RPC error.
#[derive(Debug)]
pub(crate) enum AuthFailure {
    /// `401`: the token does not validate; the reason goes into `WWW-Authenticate`.
    Invalid(String),
    /// `403 group_required`: the token carries none of `allowed_groups` (D4).
    NotInGroup,
    /// `503`: the JWKS or the binding table could not be read.
    Unavailable,
    /// `403 key_revoked`: the token's key was revoked (ADR-098 Amendment 5).
    KeyRevoked,
}

impl AuthFailure {
    /// The listener's response for this failure.
    pub(crate) fn into_response(self, config: &ResourceServerConfig) -> Box<Response<Full<Bytes>>> {
        Box::new(match self {
            AuthFailure::Invalid(reason) => unauthorized(config, &reason),
            AuthFailure::NotInGroup => group_refusal(),
            AuthFailure::KeyRevoked => kinded_response(
                StatusCode::FORBIDDEN,
                "access_denied",
                mae_mcp::protocol::McpError::key_revoked(KEY_REVOKED.to_string()),
            ),
            AuthFailure::Unavailable => json_response(
                StatusCode::SERVICE_UNAVAILABLE,
                serde_json::json!({"error": "temporarily_unavailable"}),
            ),
        })
    }
}

/// Why a revoked key is refused, on every transport.
pub(crate) const KEY_REVOKED: &str =
    "this key was revoked when its binding was removed; the daemon's operator unrevokes it";

/// The refusal for a token that validated but lacks a required group (D4):
/// `403`, since the credential is good and the session is not authorised.
fn group_refusal() -> Response<Full<Bytes>> {
    kinded_response(
        StatusCode::FORBIDDEN,
        "insufficient_scope",
        mae_mcp::protocol::McpError::group_required(
            "this token carries none of the groups oauth.allowed_groups names".to_string(),
        ),
    )
}

/// An HTTP refusal `{error, error_description, kind, …extra}` built from a
/// kinded [`McpError`](mae_mcp::protocol::McpError): the kind and its extra
/// fields come from the one constructor `ERROR_KINDS` is checked against.
pub(crate) fn kinded_response(
    status: StatusCode,
    error: &str,
    refusal: mae_mcp::protocol::McpError,
) -> Response<Full<Bytes>> {
    let mut body = match refusal.data.as_deref() {
        Some(serde_json::Value::Object(m)) => m.clone(),
        _ => serde_json::Map::new(),
    };
    body.insert("error".into(), error.into());
    body.insert("error_description".into(), refusal.message.into());
    json_response(status, serde_json::Value::Object(body))
}

async fn validate_token(
    token: &str,
    config: &ResourceServerConfig,
    jwks: Option<&JwksCache>,
    self_issue: Option<&oauth_self_issue::SelfIssueConfig>,
) -> Result<ValidatedPrincipal, AuthFailure> {
    // ADR-067 Phase D3: a cheap, unauthenticated header PEEK (never the
    // signature -- that's still verified below, by the real validator for
    // whichever population this token claims membership in) decides which
    // of two entirely separate validators runs. `kid == "self"` never
    // collides with a real external JWKS key id, and `self_issue` being
    // `None` (the config gate, principle #12) means this branch is
    // unreachable regardless of what any token claims -- a `kid: "self"`
    // token on a daemon that never opted in just falls through to the
    // ordinary JWKS path below, where it fails as an unknown key like any
    // other bogus `kid`.
    let self_issue_ctx = self_issue.filter(|_| {
        jsonwebtoken::decode_header(token)
            .ok()
            .and_then(|h| h.kid)
            .as_deref()
            == Some(oauth_self_issue::SELF_ISSUED_KID)
    });
    if let Some(si) = self_issue_ctx {
        let daemon_pubkey = si.identity.public().to_bytes();
        return oauth_self_issue::validate_self_issued_token(token, &daemon_pubkey, &si.audience)
            .map_err(|e| {
                tracing::debug!(?e, "self-issued bearer token rejected");
                AuthFailure::Invalid(format!("{e:?}"))
            });
    }

    // No external issuer configured: a self-issued-only deployment. Refused as
    // an AUTH failure (401), never as the 503 a failed JWKS fetch produces --
    // nothing is temporarily unavailable, and a client would retry a 503.
    let Some(jwks) = jwks else {
        return Err(AuthFailure::Invalid(
            "no external token issuer is configured on this daemon (oauth.jwks_url is \
             unset); only its own self-issued tokens are accepted"
                .to_string(),
        ));
    };
    let keys = jwks.get().await.map_err(|e| {
        tracing::warn!(error = %e, "failed to fetch JWKS");
        AuthFailure::Unavailable
    })?;
    validate_bearer_token(token, &keys, config).map_err(|e| {
        tracing::debug!(?e, "bearer token rejected");
        match e {
            TokenValidationError::NotInAllowedGroup => AuthFailure::NotInGroup,
            e => AuthFailure::Invalid(format!("{e:?}")),
        }
    })
}

/// Every response body the listener sends: a whole one, or a blob streamed
/// from disk (ADR-115).
pub(crate) type ResponseBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

/// A whole-body response as a [`ResponseBody`].
pub(crate) fn boxed(r: Response<Full<Bytes>>) -> Response<ResponseBody> {
    use http_body_util::BodyExt;
    r.map(|b| b.map_err(|never| match never {}).boxed())
}

/// The listener's service. With the activity record on (ADR-120), every
/// recorded route runs inside its scope and is answered only once its event
/// has committed; the public surface is not recorded (D1).
pub(crate) async fn serve(
    req: Request<Incoming>,
    listener: Arc<Listener>,
    conn: Arc<ConnGuard>,
) -> Result<Response<ResponseBody>, std::convert::Infallible> {
    let route = Route::of(&req, &listener);
    if let Some(record) = listener.activity.clone() {
        if let Some(class) = crate::oauth_activity::class_of(route, &req, &listener) {
            return Ok(
                crate::oauth_activity::recorded(req, listener, conn, record, route, class).await,
            );
        }
    }
    Ok(dispatch(route, req, listener, conn).await)
}

/// Serve `req` on the branch [`Route::of`] chose for it.
pub(crate) async fn dispatch(
    route: Route,
    req: Request<Incoming>,
    listener: Arc<Listener>,
    conn: Arc<ConnGuard>,
) -> Response<ResponseBody> {
    match route {
        Route::Prm => boxed(json_response(
            StatusCode::OK,
            protected_resource_metadata(&listener.config),
        )),
        Route::Health => boxed(crate::oauth_activity::health(&listener)),
        Route::SiteAsset => boxed(site_asset(&req, &listener.config.site_components)),
        Route::Blob => {
            let routes = listener.blobs.clone().expect("Route::Blob only with blobs");
            crate::oauth_blobs::handle(req, &listener, &routes).await
        }
        Route::BlobsOff => boxed(kinded_response(
            StatusCode::NOT_FOUND,
            "not_found",
            mae_mcp::protocol::McpError::attachments_disabled(
                "attachments are not enabled on this daemon (oauth.attachments_enabled)".into(),
            ),
        )),
        Route::Ws => boxed(crate::ws::handle(req, Arc::clone(&listener), conn).await),
        Route::Binding => {
            let routes = listener
                .binding_routes
                .as_ref()
                .expect("Route::Binding only with the routes");
            boxed(crate::oauth_binding::handle(req, &listener, routes).await)
        }
        Route::Authenticated => boxed(handle_request(req, &listener).await),
    }
}

/// An authenticated request that is not one of the other routes: the live
/// site, when enabled, or JSON-RPC. Once a token validates: if the request
/// carries a parseable JSON-RPC body AND `kb_query_enabled` AND a `DocStore`
/// is available, dispatch it as a `kb/query.*` call (ADR-053/Phase G);
/// otherwise fall back to the plain diagnostic response (ADR-052) — keeps
/// `mae-daemon doctor`-style bare bearer-verification working unchanged for
/// callers that never send a body.
async fn handle_request(req: Request<Incoming>, listener: &Listener) -> Response<Full<Bytes>> {
    let config = &listener.config;
    let doc_store = listener.doc_store.as_ref();
    let Some(token) = extract_bearer_token(&req).map(str::to_string) else {
        return unauthorized(config, "missing bearer token");
    };
    let principal = match authenticate(&token, listener).await {
        Ok(p) => p,
        Err(resp) => return *resp,
    };

    // ADR-119 L1a: the live KB site, read-only, when enabled. Authenticated
    // like every route here; the KB's read gate decides the rest.
    if config.site_enabled {
        match site_request(req.uri().path()) {
            Some(Some((kb_id, view))) => {
                crate::oauth_activity::target(&kb_id, None, None);
                return site_route(&req, listener, &principal, &kb_id, &view).await;
            }
            Some(None) => return site_response(StatusCode::NOT_FOUND, "not found".into()),
            None => {}
        }
    }

    // Read the body (never done before this phase) to see if this is a
    // kb/query.* JSON-RPC call. An empty/unparseable body is not an error —
    // it's exactly what a bare bearer-verification probe sends. The size
    // limit is enforced by `Limited` DURING the read (errors mid-stream once
    // the budget is exceeded), not after collecting into memory — an
    // authenticated caller cannot force unbounded server-side buffering by
    // sending an oversized body, regardless of `kb_query_enabled`.
    let body_bytes = match read_limited_body(req, config).await {
        Ok(b) => b,
        Err(resp) => return *resp,
    };

    let rpc_request: Option<mae_mcp::protocol::JsonRpcRequest> = if body_bytes.is_empty() {
        None
    } else {
        serde_json::from_slice(&body_bytes).ok()
    };
    if let Some(rpc) = &rpc_request {
        let params = rpc.params.clone().unwrap_or(serde_json::Value::Null);
        crate::oauth_activity::rpc(&rpc.method, &params);
    }

    let body = route_authenticated_request(
        rpc_request,
        config,
        doc_store,
        &principal,
        listener.quota.as_ref(),
    )
    .await;
    crate::oauth_activity::rpc_answer(&body);
    json_response(StatusCode::OK, body)
}

/// Whether `path` is the site's (`Some`), and if so which view (`Some(None)`:
/// the site's not-found). Every path under `/kb/` is the site's, so one that
/// names no view gets the site's not-found, never the bearer probe the rest of
/// the listener answers: `/kb/<kb-id>` without its slash once answered 200
/// with JSON (A5: one not-found for every non-page).
pub(crate) fn site_request(path: &str) -> Option<Option<(String, mae_daemon::site::View)>> {
    path.starts_with("/kb/").then(|| site_path(path))
}

/// `/kb/<kb-id>/<id>`, with `<id>` percent-decoded. One segment each: any
/// other shape is not a site path.
pub(crate) fn site_path(path: &str) -> Option<(String, mae_daemon::site::View)> {
    use mae_daemon::site::View;
    let rest = path.strip_prefix("/kb/")?;
    let (kb, rest) = rest.split_once('/')?;
    if kb.is_empty() {
        return None;
    }
    let view = match rest.split_once('/') {
        // `/kb/<kb-id>/`: the KB's home page (Amendment 2 B3). Which node
        // is the route's to look up, from configuration.
        None if rest.is_empty() => View::Home(None),
        // `tags` is reserved (a page cannot hold it, P-166): the tag index.
        None if rest == "tags" => View::Tags,
        // Also reserved: the content index (P-77).
        None if rest == "index.json" => View::Index,
        // And the explorer's data (Amendment 3).
        None if rest == "explorer.json" => View::Explorer,
        None => View::Page(percent_decode(rest)?),
        Some(("tags", tag)) if !tag.is_empty() && !tag.contains('/') => {
            View::Tag(percent_decode(tag)?)
        }
        // A page a component emits (Amendment 4 H2): `site` is reserved too.
        Some(("site", name)) if !name.is_empty() && !name.contains('/') => {
            View::Site(percent_decode(name)?)
        }
        Some(_) => return None,
    };
    Some((kb.to_string(), view))
}

/// `%XX` decoded; `None` for a bad escape or text that is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3)?;
            if !h.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let h = std::str::from_utf8(h).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The home view with the node the operator declared for this KB (ADR-119
/// Amendment 2 B3): configuration, never content. Other views unchanged.
fn with_declared_home(
    view: &mae_daemon::site::View,
    config: &ResourceServerConfig,
    kb_id: &str,
) -> mae_daemon::site::View {
    use mae_daemon::site::View;
    match view {
        View::Home(_) => View::Home(config.site_home.get(kb_id).cloned()),
        other => other.clone(),
    }
}

/// The content index (P-77) as JSON.
fn index_response(entries: &[mae_site::IndexEntry]) -> Response<Full<Bytes>> {
    let pages: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            serde_json::json!({
                "id": e.id, "title": e.title, "href": e.href,
                "tags": e.tags, "links": e.links, "text": e.text,
            })
        })
        .collect();
    site_json(serde_json::json!({ "pages": pages }).to_string())
}

/// A JSON answer with the site's headers: the content index, the explorer.
fn site_json(body: String) -> Response<Full<Bytes>> {
    let mut r = site_response(StatusCode::OK, body);
    r.headers_mut().insert(
        "content-type",
        hyper::header::HeaderValue::from_static("application/json; charset=utf-8"),
    );
    r
}

/// One live-site request (ADR-119 L1a): `GET` only, charged as a scan, and
/// every refusal answered as one not-found (D7).
async fn site_route(
    req: &Request<Incoming>,
    listener: &Listener,
    principal: &ValidatedPrincipal,
    kb_id: &str,
    view: &mae_daemon::site::View,
) -> Response<Full<Bytes>> {
    // ADR-117 Amendment 2: the request's own groups, for a page read through
    // the sign-in's group claim.
    let page = site_page(req, listener, principal, kb_id, view);
    mae_daemon::directory::claims::scope(principal, page).await
}

/// [`site_route`], inside the request's claims scope.
async fn site_page(
    req: &Request<Incoming>,
    listener: &Listener,
    principal: &ValidatedPrincipal,
    kb_id: &str,
    view: &mae_daemon::site::View,
) -> Response<Full<Bytes>> {
    use mae_daemon::site;
    let config = &listener.config;
    if req.method() != hyper::Method::GET {
        return site_response(StatusCode::METHOD_NOT_ALLOWED, "method not allowed".into());
    }
    let not_found = || site_response(StatusCode::NOT_FOUND, "not found".into());
    let Some(store) = listener.doc_store.as_ref() else {
        return not_found();
    };
    // A page derivation reads the whole KB: charged as a scan, to the
    // caller's own principal. Held for the whole request, like kb/query.*'s
    // lease.
    let _lease = match mae_daemon::quota::charge_or_reject(
        listener.quota.as_ref(),
        Some(&principal.principal),
        "kb/query.list",
        serde_json::Value::Null,
    ) {
        Ok(lease) => lease,
        Err(_) => return site_response(StatusCode::TOO_MANY_REQUESTS, "quota exceeded".into()),
    };
    // G5.7: a page of a KB a directory grant reaches is served under it.
    let via = mae_daemon::directory::reader::read_as(store, principal, kb_id).await;
    let principal = via.as_ref().unwrap_or(principal);
    if principal.credential == oauth_self_issue::Credential::IdpUnbound {
        return not_found();
    }
    let view = with_declared_home(view, config, kb_id);
    // The site's title and home link (P-16): only on a page the reader can
    // read; every refusal below stays the one identical not-found (A5).
    let home = format!("/kb/{kb_id}/");
    let chrome = site::Chrome {
        lang: &config.site_locale,
        site: config
            .site_title
            .get(kb_id)
            .map(|t| (t.as_str(), home.as_str())),
        slots: None,
    };
    let components = config
        .site_components
        .for_kb(kb_id)
        .map(|components| site::ComponentsFor {
            components,
            locale: config.site_locale.clone(),
        });
    let page = site::view(
        store,
        kb_id,
        &view,
        Some(&principal.principal),
        site::SiteLimits {
            max_scan_nodes: config.kb_query_max_scan_nodes,
            max_body_bytes: config.kb_query_max_body_bytes,
        },
        &site_options(config),
        components,
    )
    .await;
    crate::oauth_activity::site_target(kb_id, &view, &page);
    site_answer(page, chrome)
}

/// What the site route derives with: the operator's hidden namespaces, and
/// the process's highlighter for source blocks (ADR-119 D12).
pub(crate) fn site_options(config: &ResourceServerConfig) -> mae_site::SiteOptions {
    mae_site::SiteOptions {
        hidden_namespaces: config.site_hidden_namespaces.clone(),
        highlighter: Some(mae_daemon::site_highlight::shared()),
    }
}

/// The response for a derived site answer. The chrome (the site's title, the
/// page's slots) reaches only a page or listing the reader can read: every
/// refusal is the same body whatever the configuration (A5), so it says
/// nothing about which KBs exist (`a_refusal_never_carries_the_site_title`).
pub(crate) fn site_answer(
    page: mae_daemon::site::SitePage,
    chrome: mae_daemon::site::Chrome<'_>,
) -> Response<Full<Bytes>> {
    use mae_daemon::site::{self, Chrome, SitePage};
    let with = |slots| Chrome { slots, ..chrome };
    match page {
        SitePage::Found {
            title,
            html,
            backlinks,
            tags,
            toc,
            explorer,
            slots,
        } => site_response(
            StatusCode::OK,
            site::document(
                with(slots.as_ref()),
                &title,
                &html,
                &backlinks,
                &tags,
                &toc,
                explorer.as_ref(),
            ),
        ),
        SitePage::Component {
            title,
            html,
            explorer,
            slots,
        } => site_response(
            StatusCode::OK,
            site::component_document(with(slots.as_ref()), &title, &html, explorer.as_ref()),
        ),
        SitePage::Index(entries) => index_response(&entries),
        SitePage::Explorer(json) => site_json(json),
        SitePage::Listing {
            kind,
            items,
            explorer,
            slots,
        } => site_response(
            StatusCode::OK,
            site::listing_document(with(slots.as_ref()), &kind, &items, explorer.as_ref()),
        ),
        SitePage::NotFound => site_response(StatusCode::NOT_FOUND, "not found".into()),
        SitePage::TooLarge => site_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "this KB is larger than the live site's bounds: the operator can raise \
             [oauth] kb_query_max_scan_nodes (nodes) or kb_query_max_body_bytes (one node's \
             title, body or properties)"
                .into(),
        ),
    }
}

/// One site asset by its content-addressed name: the runtime's own
/// (`mae_site::assets`) or a component's (`SiteComponents::asset`, H1),
/// immutable for a year, since a change always gets a new name. Any other
/// path under the prefix, or a method but GET, is the site's 404.
pub(crate) fn site_asset(
    req: &Request<Incoming>,
    components: &mae_daemon::site_components::SiteComponents,
) -> Response<Full<Bytes>> {
    if req.method() != hyper::Method::GET {
        return site_response(StatusCode::NOT_FOUND, "not found".into());
    }
    asset_response(req.uri().path(), components)
}

/// The asset at `path`, or the site's 404 (see [`site_asset`]).
pub(crate) fn asset_response(
    path: &str,
    components: &mae_daemon::site_components::SiteComponents,
) -> Response<Full<Bytes>> {
    let (content_type, body) = match mae_site::assets::at(path) {
        Some(a) => (a.content_type, Bytes::from_static(a.body.as_bytes())),
        None => match components.asset(path) {
            Some(a) => (a.content_type, Bytes::from(a.body.to_string())),
            None => return site_response(StatusCode::NOT_FOUND, "not found".into()),
        },
    };
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", content_type)
        .header("content-security-policy", mae_daemon::site::CSP)
        .header("x-content-type-options", "nosniff")
        .header("cache-control", "public, max-age=31536000, immutable")
        .body(Full::new(body))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

/// An HTML (or plain refusal) response with the site's headers: its CSP,
/// no sniffing, no referrer, no caching of a reader's private page.
fn site_response(status: StatusCode, body: String) -> Response<Full<Bytes>> {
    let ctype = if status == StatusCode::OK {
        "text/html; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    let mut resp = Response::builder()
        .status(status)
        .header("content-type", ctype)
        .header("content-security-policy", mae_daemon::site::CSP)
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .header("cache-control", "private, no-store")
        .body(Full::new(Bytes::from(body)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if !status.is_success() {
        let kind = crate::oauth_activity::status_kind(status);
        resp.extensions_mut()
            .insert(crate::oauth_activity::RefusalKind(kind));
    }
    resp
}

/// Read an authenticated request's body under `max_request_body_bytes`,
/// enforced DURING the read. An unreadable body reads as empty (what a bare
/// probe sends); one over the limit is the `413` to send.
pub(crate) async fn read_limited_body(
    req: Request<Incoming>,
    config: &ResourceServerConfig,
) -> Result<Bytes, Box<Response<Full<Bytes>>>> {
    let limited_body = http_body_util::Limited::new(req.into_body(), config.max_request_body_bytes);
    match http_body_util::BodyExt::collect(limited_body).await {
        Ok(collected) => Ok(collected.to_bytes()),
        Err(e)
            if e.downcast_ref::<http_body_util::LengthLimitError>()
                .is_some() =>
        {
            tracing::debug!(
                limit = config.max_request_body_bytes,
                "request body exceeded size limit"
            );
            Err(Box::new(json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                serde_json::json!({
                    "error": "payload_too_large",
                    "error_description": format!(
                        "request body exceeds the {}-byte limit",
                        config.max_request_body_bytes
                    ),
                }),
            )))
        }
        Err(e) => {
            tracing::debug!(error = %e, "failed to read request body");
            Ok(Bytes::new())
        }
    }
}

/// The routing decision `handle_request` makes once a bearer token has
/// already validated — split out (ADR-053/Phase G, #382) so it's directly
/// unit-testable without a live HTTP connection (constructing a real
/// `Request<Incoming>` body outside an actual hyper connection isn't
/// straightforward; this function needs only already-parsed pieces).
pub(crate) async fn route_authenticated_request(
    rpc_request: Option<mae_mcp::protocol::JsonRpcRequest>,
    config: &ResourceServerConfig,
    doc_store: Option<&Arc<DocStore>>,
    principal: &ValidatedPrincipal,
    quota: &dyn mae_daemon::quota::QuotaCharger,
) -> serde_json::Value {
    // ADR-117 Amendment 2: the request's own groups, for a read through the
    // sign-in's group claim; nothing else enters this scope.
    let answer = route_rpc(rpc_request, config, doc_store, principal, quota);
    mae_daemon::directory::claims::scope(principal, answer).await
}

/// [`route_authenticated_request`], inside the request's claims scope.
async fn route_rpc(
    rpc_request: Option<mae_mcp::protocol::JsonRpcRequest>,
    config: &ResourceServerConfig,
    doc_store: Option<&Arc<DocStore>>,
    principal: &ValidatedPrincipal,
    quota: &dyn mae_daemon::quota::QuotaCharger,
) -> serde_json::Value {
    match (rpc_request, config.kb_query_enabled, doc_store) {
        (Some(mut rpc), true, Some(store)) => {
            let limits = mae_daemon::kb_query::KbQueryLimits {
                max_body_bytes: config.kb_query_max_body_bytes,
                max_scan_nodes: config.kb_query_max_scan_nodes,
                search_max_nodes: config.kb_query_search_max_nodes,
                max_search_results: config.kb_query_max_search_results,
                max_model_nodes: config.kb_query_max_model_nodes,
                max_model_ports: config.kb_query_max_model_ports,
            };
            let params = rpc.params.take().unwrap_or(serde_json::Value::Null);
            // ADR-060 Phase C (#456): each listener charges at its OWN entry —
            // `kb_query::dispatch` is deliberately not the chokepoint, since the
            // collab path reaches it having already charged. See ADR-060's #456 note.
            let _lease = match mae_daemon::quota::charge_or_reject(
                quota,
                Some(&principal.principal),
                &rpc.method,
                rpc.id.clone(),
            ) {
                Ok(lease) => lease,
                Err(resp) => return serde_json::to_value(&resp).unwrap_or(serde_json::Value::Null),
            };
            answer_charged(rpc, &params, (config, store, principal, limits)).await
        }
        // kb_query_enabled=true but no DocStore exists to serve from
        // (collab.enabled=false) — a DISTINCT condition from "disabled"
        // below, and the caller sent a real RPC it deserves a real
        // JSON-RPC-shaped error for, not the bare unauthenticated-probe
        // diagnostic the true no-body case gets.
        (Some(rpc), true, None) => serde_json::to_value(mae_mcp::protocol::JsonRpcResponse::error(
            rpc.id,
            mae_mcp::protocol::McpError::kb_query_unavailable(
                "kb/query.* is enabled but no DocStore is available on this daemon \
                 (collab.enabled is false)"
                    .to_string(),
            ),
        ))
        .unwrap_or(serde_json::Value::Null),
        (Some(rpc), false, _) => serde_json::to_value(mae_mcp::protocol::JsonRpcResponse::error(
            rpc.id,
            mae_mcp::protocol::McpError::kb_query_unavailable(
                "kb/query.* is disabled on this daemon (oauth.kb_query_enabled is false)"
                    .to_string(),
            ),
        ))
        .unwrap_or(serde_json::Value::Null),
        // No RPC body sent at all — the plain bearer-verification probe
        // case (ADR-052), never touched by the kb_query_enabled/doc_store
        // distinctions above since there's no request `id` to shape a
        // JSON-RPC error response around.
        (None, _, _) => probe_answer(principal, config),
    }
}

/// One authenticated method's answer, by family: `kb/review.*` (ADR-113 E9,
/// for any bearer principal the KB admits; the module applies its own
/// gate), the history reads (ADR-116 D7, gated as on `/ws`), else
/// `kb/query.*`.
async fn answer_rpc(
    method: &str,
    params: &serde_json::Value,
    store: &DocStore,
    principal: &ValidatedPrincipal,
    limits: mae_daemon::kb_query::KbQueryLimits,
) -> Result<serde_json::Value, mae_mcp::protocol::McpError> {
    if mae_daemon::review::is_review_method(method) {
        let review = mae_daemon::review::dispatch(method, params, store, principal, limits);
        let (answer, as_auditor) = mae_daemon::audit::observed(review).await;
        if as_auditor {
            crate::oauth_activity::acting_as(mae_daemon::audit::ROLE);
        }
        return answer;
    }
    let caller = mae_daemon::collab_handler::Caller::signed_in(principal);
    // ADR-125 D5: purge here only, where the sign-in's claims were verified
    if mae_daemon::node_bin_purge::METHODS.contains(&method) {
        return mae_daemon::node_bin_purge::dispatch(method, params, store, principal).await;
    }
    if mae_daemon::node_bin_reads::METHODS.contains(&method) {
        let hub = mae_sync::kb::Transport::Hub;
        return mae_daemon::node_bin_reads::dispatch(method, params, store, caller, hub).await;
    }
    if let Some(read) =
        mae_daemon::collab_handler::history_https_read(method, params, store, caller).await
    {
        return read;
    }
    mae_daemon::kb_query::dispatch(method, params, store, caller, limits).await
}

/// `kb/query.capabilities` with `home_node`: the node the operator declared
/// as this KB's home page (`[oauth.site_home]`, ADR-119 Amendment 2 B3), only
/// when it reads for this caller in its own view (`kb/query.get`, so a
/// reader of a review-enabled KB gets it only once published). Otherwise
/// the key is absent and a client falls back to the index: the answer never
/// names a node the caller cannot open.
async fn with_home_node(
    mut caps: serde_json::Value,
    params: &serde_json::Value,
    (config, store, principal, limits): (
        &ResourceServerConfig,
        &DocStore,
        &ValidatedPrincipal,
        mae_daemon::kb_query::KbQueryLimits,
    ),
) -> serde_json::Value {
    let Some(node) = params["kb_id"]
        .as_str()
        .and_then(|kb| config.site_home.get(kb).map(|n| (kb, n)))
    else {
        return caps;
    };
    let get = serde_json::json!({"kb_id": node.0, "node_id": node.1});
    if answer_rpc("kb/query.get", &get, store, principal, limits)
        .await
        .is_ok()
    {
        caps["home_node"] = serde_json::json!(node.1);
    }
    caps
}

/// The bare probe's answer: who the token resolved to, and how they signed in.
fn probe_answer(
    principal: &ValidatedPrincipal,
    config: &ResourceServerConfig,
) -> serde_json::Value {
    serde_json::json!({
        "principal": principal.principal,
        "kind": principal.kind.as_str(),
        "resource": config.canonical_resource_uri,
        "sign_in": sign_in_report(principal, config),
    })
}

/// The bare probe's view of how the caller signed in (ADR-098): the claims as
/// read, and which configured value, if any, meets the second-factor rule.
/// `null` for a self-issued token, which is no sign-in.
fn sign_in_report(
    principal: &ValidatedPrincipal,
    config: &ResourceServerConfig,
) -> serde_json::Value {
    let Some(s) = principal.sign_in.as_ref() else {
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "amr": s.amr,
        "acr": s.acr,
        "auth_time": s.auth_time,
        "groups": s.groups,
        "second_factor": s.second_factor(&config.second_factor),
    })
}

/// A charged `kb/query.*` or `kb/review.*` request's answer: under a
/// directory grant when one admits the read (G5.7); the unbound subject's
/// answer (C1); otherwise the method's own, with `my_kbs`' directory KBs and
/// `capabilities`' home node added.
async fn answer_charged(
    rpc: mae_mcp::protocol::JsonRpcRequest,
    params: &serde_json::Value,
    (config, store, principal, limits): (
        &ResourceServerConfig,
        &DocStore,
        &ValidatedPrincipal,
        mae_daemon::kb_query::KbQueryLimits,
    ),
) -> serde_json::Value {
    // G5.7: a read of a KB a directory grant reaches, by a sign-in the
    // KB does not otherwise admit, is answered under the grant.
    let via = match mae_daemon::directory::reader::kb_of(&rpc.method, params) {
        Some(kb) => mae_daemon::directory::reader::read_as(store, principal, kb).await,
        None => None,
    };
    let own = principal;
    let principal = via.as_ref().unwrap_or(principal);
    // C1: an unbound subject is a member of nothing, decided here and
    // never by comparing its string with a member list.
    if principal.credential == oauth_self_issue::Credential::IdpUnbound {
        let answer = unbound_answer(rpc.id, &rpc.method, principal.kind.as_str());
        return with_directory_kbs(answer, &rpc.method, store, own, limits).await;
    }
    let answer = answer_rpc(&rpc.method, params, store, principal, limits).await;
    let answer = match answer {
        Ok(own_kbs) if rpc.method == "kb/query.my_kbs" => {
            let grants = mae_daemon::directory::reader::with_directory_kbs;
            Ok(grants(store, own, own_kbs, limits).await)
        }
        other => other,
    };
    let answer = match answer {
        Ok(caps) if rpc.method == "kb/query.capabilities" => {
            let home = (config, store, principal, limits);
            Ok(with_home_node(caps, params, home).await)
        }
        other => other,
    };
    let rpc_response = match answer {
        Ok(result) => mae_mcp::protocol::JsonRpcResponse::success(rpc.id, result),
        Err(e) => mae_mcp::protocol::JsonRpcResponse::error(rpc.id, e),
    };
    serde_json::to_value(&rpc_response).unwrap_or(serde_json::Value::Null)
}

/// `my_kbs`'s answer to an unbound subject, with the KBs a directory grant
/// reaches (G5.7); every other answer as it is.
async fn with_directory_kbs(
    answer: serde_json::Value,
    method: &str,
    store: &DocStore,
    own: &ValidatedPrincipal,
    limits: mae_daemon::kb_query::KbQueryLimits,
) -> serde_json::Value {
    if method != "kb/query.my_kbs" {
        return answer;
    }
    let mut answer = answer;
    let kbs = answer["result"].take();
    answer["result"] =
        mae_daemon::directory::reader::with_directory_kbs(store, own, kbs, limits).await;
    answer
}

/// What an unbound IdP subject gets from `kb/query.*` and `kb/review.*`
/// (ADR-098 Amendment 1, C1): the two caller-scoped lists (`my_kbs`,
/// `my_pending`) answer empty, and every other method the refusal a
/// non-member gets.
fn unbound_answer(id: serde_json::Value, method: &str, kind: &str) -> serde_json::Value {
    let resp = if method == "kb/query.my_kbs" {
        mae_mcp::protocol::JsonRpcResponse::success(id, serde_json::json!({"kbs": []}))
    } else if method == "kb/review.my_pending" {
        mae_mcp::protocol::JsonRpcResponse::success(id, mae_daemon::review::empty_pending(kind))
    } else {
        mae_mcp::protocol::JsonRpcResponse::error(
            id,
            mae_mcp::protocol::McpError::not_member(
                "this identity-provider subject is not bound to a member key".to_string(),
            ),
        )
    };
    serde_json::to_value(&resp).unwrap_or(serde_json::Value::Null)
}

/// Runs the OAuth-protected HTTPS listener until the process shuts down.
/// Never called unless `OAuthConfig::enabled` is true (checked by the
/// caller) — this listener does not exist at all for the common case of a
/// solo/local-only daemon. `doc_store` is `Some` only when `collab.enabled`
/// (ADR-053/Phase G, #382) — `kb/query.*` has nothing to serve from
/// otherwise, regardless of `kb_query_enabled`; `handle_request` reports
/// this distinctly from "disabled" (see its `_` fallback below).
///
/// `limiter` bounds concurrent connections (ADR-054's `#342` failure class —
/// found missing here via an independent security review: every OTHER
/// listener in this daemon — collab TCP, KB Unix socket, P2P mesh — already
/// had this cap; this one, added later, didn't. Checked immediately after
/// `accept()`, before the TLS handshake, so a connection at capacity costs
/// nothing beyond the accept itself, matching the P2P listener's own
/// placement). The TLS handshake itself is wrapped in
/// `collab_handler::HANDSHAKE_TIMEOUT_SECS` (reused, not a new constant) —
/// without it, a client that opens the TCP connection and then stalls the
/// TLS handshake parks one task+socket per connection forever, the same
/// failure class just at an earlier step than the P2P mesh's own
/// post-handshake `accept_bi` timeout. After the handshake,
/// `request_head_timeout` bounds every wait for a request head
/// (`oauth_head_timeout`).
/// Everything a request on this listener can need, shared by every connection.
pub(crate) struct Listener {
    pub config: ResourceServerConfig,
    /// ADR-111 P1: the external-issuer path exists only when an issuer is
    /// configured. A self-issued-only deployment builds no JWKS client at all.
    pub jwks: Option<JwksCache>,
    pub doc_store: Option<Arc<DocStore>>,
    pub self_issue: Option<oauth_self_issue::SelfIssueConfig>,
    pub quota: Arc<dyn mae_daemon::quota::QuotaCharger>,
    /// The sync WebSocket (ADR-099): `Some` only when `ws_enabled` and its
    /// prerequisites hold (see `main.rs`).
    pub ws: Option<crate::ws::WsState>,
    /// ADR-098 D3: the binding table an external token resolves through.
    /// `None` (it could not be opened): every external token stays unbound.
    pub bindings: Option<Arc<mae_daemon::identity_binding::BindingStore>>,
    /// ADR-098 Amendment 1, C2: the proof-of-possession routes, `Some` only
    /// when `identity_binding_enabled` and the table is open.
    pub binding_routes: Option<crate::oauth_binding::BindingRoutes>,
    /// ADR-115: a KB's attachments, `Some` only when `attachments_enabled`
    /// and a `DocStore` exists.
    pub blobs: Option<Arc<crate::oauth_blobs::BlobRoutes>>,
    /// ADR-120: the activity record, `Some` only when `[activity] enabled`.
    /// `None`: nothing is recorded and no response carries a session id.
    pub activity: Option<Arc<mae_daemon::activity::writer::ActivityRecord>>,
    /// How long a connection may have no request in progress before it is
    /// closed (`oauth_head_timeout`). Zero: no limit.
    pub request_head_timeout: Duration,
}

impl Listener {
    /// Attach the binding table, and (when `routes` is `Some`) the routes that
    /// add to it by proof of possession.
    pub(crate) fn with_identity_binding(
        mut self,
        bindings: Option<Arc<mae_daemon::identity_binding::BindingStore>>,
        routes: Option<crate::oauth_binding::BindingRoutes>,
    ) -> Self {
        self.binding_routes = routes.filter(|_| bindings.is_some());
        self.bindings = bindings;
        self
    }

    /// Attach the activity record (ADR-120).
    pub(crate) fn with_activity(
        mut self,
        activity: Option<Arc<mae_daemon::activity::writer::ActivityRecord>>,
    ) -> Self {
        self.activity = activity;
        self
    }

    /// `[oauth] request_head_timeout_secs`.
    pub(crate) fn with_request_head_timeout(mut self, limit: Duration) -> Self {
        self.request_head_timeout = limit;
        self
    }

    /// Attach the blob routes (ADR-115).
    pub(crate) fn with_blobs(mut self, blobs: Option<Arc<crate::oauth_blobs::BlobRoutes>>) -> Self {
        self.blobs = blobs;
        self
    }

    pub(crate) fn new(
        config: ResourceServerConfig,
        doc_store: Option<Arc<DocStore>>,
        self_issue: Option<oauth_self_issue::SelfIssueConfig>,
        quota: Arc<dyn mae_daemon::quota::QuotaCharger>,
        ws: Option<crate::ws::WsState>,
    ) -> Result<Self, String> {
        let jwks = match config.jwks_url.is_empty() {
            true => None,
            false => Some(JwksCache::new(
                config.jwks_url.clone(),
                config.jwks_ca_file.as_deref(),
            )?),
        };
        Ok(Listener {
            config,
            jwks,
            doc_store,
            self_issue,
            quota,
            ws,
            bindings: None,
            binding_routes: None,
            blobs: None,
            activity: None,
            request_head_timeout: Duration::from_secs(
                crate::oauth_head_timeout::DEFAULT_REQUEST_HEAD_TIMEOUT_SECS,
            ),
        })
    }
}

pub async fn run_oauth_listener(
    state: Listener,
    bind: std::net::SocketAddr,
    (cert_path, key_path): (&Path, &Path),
    limiter: ConnLimiter,
) -> std::io::Result<()> {
    let tls_config = load_tls_config(cert_path, key_path).map_err(std::io::Error::other)?;
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls_config));
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(%bind, resource = %state.config.canonical_resource_uri, "OAuth HTTPS listener started");
    accept_loop(state, listener, acceptor, limiter).await
}

/// Accept, cap, handshake and serve, on an already bound `listener`.
pub(crate) async fn accept_loop(
    state: Listener,
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    limiter: ConnLimiter,
) -> std::io::Result<()> {
    let state = Arc::new(state);

    loop {
        let (tcp_stream, peer_addr) = match listener.accept().await {
            Ok(conn) => conn,
            Err(e) => {
                tracing::warn!(error = %e, "OAuth listener accept failed");
                continue;
            }
        };
        mae_mcp::tune_request_stream(&tcp_stream);
        let Some(guard) = limiter.try_acquire() else {
            tracing::warn!(
                active = limiter.current(),
                %peer_addr,
                "OAuth listener: connection cap reached, rejecting new connection"
            );
            continue;
        };
        let acceptor = acceptor.clone();
        let state = Arc::clone(&state);

        tokio::spawn(async move {
            // Shared, not owned: an upgraded WebSocket outlives this task and
            // keeps the connection's ONE slot until it closes (ADR-099 D2 —
            // N documents over one socket are one connection).
            let guard = Arc::new(guard);
            let tls_stream = match tokio::time::timeout(
                Duration::from_secs(collab_handler::HANDSHAKE_TIMEOUT_SECS),
                acceptor.accept(tcp_stream),
            )
            .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    tracing::debug!(error = %e, %peer_addr, "TLS handshake failed");
                    return;
                }
                Err(_) => {
                    tracing::debug!(
                        %peer_addr,
                        timeout_secs = collab_handler::HANDSHAKE_TIMEOUT_SECS,
                        "TLS handshake timed out"
                    );
                    return;
                }
            };
            serve_connection(tls_stream, peer_addr, state, guard).await;
        });
    }
}

/// How many requests one connection may have in flight: HTTP/2's
/// `SETTINGS_MAX_CONCURRENT_STREAMS`, and the limit on a connection's recorded
/// requests still running (ADR-120 D5).
///
/// A recorded request runs to its commit even after its stream is reset, so
/// without a limit of its own a client could open a stream, reset it, and
/// repeat, each time leaving a request holding a commit wait. A client that
/// keeps to the advertised stream limit never meets this one, because its
/// requests end before their streams close; only a client resetting streams
/// is refused, `429`. 100 is the smallest value RFC 9113 §6.5.2 recommends
/// advertising, so no conforming client is held back further than that.
pub(crate) const MAX_REQUESTS_PER_CONNECTION: u32 = 100;

/// Serve one accepted connection (HTTP/1.1, or HTTP/2 with prior knowledge),
/// with each request's peer address and the connection's request limiter put
/// on it. `guard` is the connection's slot under the listener's cap.
pub(crate) async fn serve_connection<I>(
    io: I,
    peer_addr: std::net::SocketAddr,
    state: Arc<Listener>,
    guard: Arc<ConnGuard>,
) where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let requests =
        crate::oauth_activity::ConnRequests(ConnLimiter::new(MAX_REQUESTS_PER_CONNECTION as usize));
    let limit = state.request_head_timeout;
    let handle = move |mut req: Request<Incoming>| {
        req.extensions_mut()
            .insert(crate::oauth_activity::PeerAddr(peer_addr));
        req.extensions_mut().insert(requests.clone());
        serve(req, Arc::clone(&state), Arc::clone(&guard))
    };
    let mut builder =
        hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new());
    builder
        .http2()
        .max_concurrent_streams(MAX_REQUESTS_PER_CONNECTION);
    if let Err(e) = crate::oauth_head_timeout::serve(&builder, io, limit, handle).await {
        tracing::debug!(error = %e, %peer_addr, "connection error");
    }
}

#[cfg(test)]
#[path = "oauth_tests.rs"]
mod oauth_tests;

#[cfg(test)]
#[path = "oauth_jwks_ca_tests.rs"]
mod oauth_jwks_ca_tests;
