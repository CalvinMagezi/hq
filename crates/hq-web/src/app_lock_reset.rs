//! A forgotten app-lock PIN, reset on the phone itself (`docs/plans/one-assistant.md`, Phase 1).
//!
//! A phone that runs HQ has no shell for `hq lock clear`. So when the owner sets a PIN there, the
//! app also makes a P-256 key in the Android Keystore that signs only after the phone's own screen
//! lock (PIN, pattern or fingerprint) was passed in the last few seconds, and gives HQ its public
//! half. To reset, the app asks for a one-time challenge, has the owner unlock the phone, signs the
//! challenge and sends it with the new PIN. HQ checks the signature against the key it kept.
//!
//! Someone holding the phone but not its screen lock cannot sign, and a copied web token on another
//! machine has no key at all, so neither can reset the PIN. A phone with no screen lock gets no key.

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use base64::Engine;
use hq_db::app_lock;
use serde::Deserialize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::WsState;
use crate::app_lock_api::UNLOCK_IDLE;
use crate::error::ApiError;

/// A challenge must be signed and sent back within this long.
const CHALLENGE_TTL: Duration = Duration::from_secs(3 * 60);
/// What the phone signs: this prefix and the challenge, so a signature made for anything else
/// never resets the PIN.
const SIGNED_PREFIX: &[u8] = b"hq-lock-reset:";
/// DER `SubjectPublicKeyInfo` header for an uncompressed P-256 key: id-ecPublicKey, prime256v1,
/// and a 66-byte bit string. Android's `PublicKey.getEncoded()` gives exactly this.
const P256_SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a,
    0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

fn b64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s))
        .ok()
}

/// The stored form of a reset key: the DER, when `encoded` is a base64 P-256 public key.
pub(crate) fn parse_reset_key(encoded: &str) -> Option<Vec<u8>> {
    let der = b64(encoded)?;
    point(&der).is_some().then_some(der)
}

/// The uncompressed point (`04 || X || Y`) inside a P-256 `SubjectPublicKeyInfo`.
fn point(der: &[u8]) -> Option<&[u8]> {
    let rest = der.strip_prefix(&P256_SPKI_PREFIX[..])?;
    (rest.len() == 65 && rest[0] == 0x04).then_some(rest)
}

/// Whether `signature` (ASN.1 DER ECDSA, as Android's `SHA256withECDSA` makes it) signs the reset
/// message for `challenge` with the key in `der`.
pub(crate) fn verify(der: &[u8], challenge: &str, signature: &[u8]) -> bool {
    let Some(point) = point(der) else {
        return false;
    };
    let mut message = SIGNED_PREFIX.to_vec();
    message.extend_from_slice(challenge.as_bytes());
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, point)
        .verify(&message, signature)
        .is_ok()
}

fn json(status: StatusCode, body: serde_json::Value) -> Response {
    (status, Json(body)).into_response()
}

/// `POST /api/lock/reset/challenge`: a one-time value for the phone to sign. 409 when no phone
/// holds a reset key. A new challenge replaces the last one.
pub(crate) async fn challenge_handler(State(state): State<Arc<WsState>>) -> Response {
    match state.db_blocking(app_lock::reset_key).await {
        Ok(Some(_)) => {
            let challenge = format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            );
            *state
                .unlocks
                .challenge
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some((challenge.clone(), Instant::now()));
            Json(serde_json::json!({ "challenge": challenge })).into_response()
        }
        Ok(None) => json(
            StatusCode::CONFLICT,
            serde_json::json!({ "error": "no phone can reset this PIN" }),
        ),
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(crate) struct ResetBody {
    challenge: String,
    /// Base64 DER ECDSA signature over `hq-lock-reset:` and the challenge.
    signature: String,
    /// The new PIN.
    pin: String,
}

/// Takes the open challenge if it is `given` and still fresh. One try per challenge.
fn take_challenge(state: &WsState, given: &str, now: Instant) -> bool {
    let mut slot = state
        .unlocks
        .challenge
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match slot.take() {
        Some((c, at)) => c == given && now.duration_since(at) < CHALLENGE_TTL,
        None => false,
    }
}

/// `POST /api/lock/reset` with `{ "challenge", "signature", "pin" }`: a signature from the phone's
/// key sets the new PIN, ends every other unlock and unlocks this app.
pub(crate) async fn reset_handler(
    State(state): State<Arc<WsState>>,
    Json(body): Json<ResetBody>,
) -> Response {
    if !app_lock::valid_pin(&body.pin) {
        return ApiError::bad_request(format!(
            "a PIN is {} to {} digits",
            app_lock::MIN_PIN_DIGITS,
            app_lock::MAX_PIN_DIGITS
        ))
        .into_response();
    }
    if !take_challenge(&state, &body.challenge, Instant::now()) {
        return json(
            StatusCode::FORBIDDEN,
            serde_json::json!({ "error": "the challenge is unknown, used or too old; start the reset again on the phone" }),
        );
    }
    let Some(signature) = b64(&body.signature) else {
        return ApiError::bad_request("signature must be base64").into_response();
    };
    let key = match state.db_blocking(app_lock::reset_key).await {
        Ok(Some(k)) => k,
        Ok(None) => {
            return json(
                StatusCode::CONFLICT,
                serde_json::json!({ "error": "no phone can reset this PIN" }),
            );
        }
        Err(e) => return ApiError::internal(e).into_response(),
    };
    if !verify(&key, &body.challenge, &signature) {
        return json(
            StatusCode::FORBIDDEN,
            serde_json::json!({ "error": "the signature does not match this phone's key; start the reset again on the phone" }),
        );
    }
    let pin = body.pin;
    match state
        .db_blocking(move |conn| app_lock::set_pin(conn, &pin, chrono::Utc::now()))
        .await
    {
        Ok(()) => {
            state.unlocks.revoke_all();
            Json(serde_json::json!({
                "unlock": state.unlocks.issue(Instant::now()),
                "idle_secs": UNLOCK_IDLE.as_secs(),
            }))
            .into_response()
        }
        Err(e) => ApiError::internal(e).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    /// A phone's key: the pair, and its public half as Android encodes it.
    fn phone_key() -> (EcdsaKeyPair, String) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let mut spki = P256_SPKI_PREFIX.to_vec();
        spki.extend_from_slice(pair.public_key().as_ref());
        let encoded = base64::engine::general_purpose::STANDARD.encode(spki);
        (pair, encoded)
    }

    fn sign(pair: &EcdsaKeyPair, challenge: &str) -> String {
        let mut msg = SIGNED_PREFIX.to_vec();
        msg.extend_from_slice(challenge.as_bytes());
        let sig = pair.sign(&SystemRandom::new(), &msg).unwrap();
        base64::engine::general_purpose::STANDARD.encode(sig.as_ref())
    }

    fn state() -> Arc<WsState> {
        let dir = tempfile::tempdir().unwrap();
        Arc::new(WsState::new(dir.keep(), None))
    }

    async fn body(res: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    async fn challenge(state: &Arc<WsState>) -> String {
        let res = challenge_handler(State(state.clone())).await;
        assert_eq!(res.status(), StatusCode::OK);
        body(res).await["challenge"].as_str().unwrap().to_string()
    }

    fn reset(challenge: &str, signature: String, pin: &str) -> Json<ResetBody> {
        Json(ResetBody {
            challenge: challenge.into(),
            signature,
            pin: pin.into(),
        })
    }

    #[test]
    fn only_a_p256_public_key_is_taken() {
        let (_, encoded) = phone_key();
        assert!(parse_reset_key(&encoded).is_some());
        assert!(parse_reset_key("not base64 at all!").is_none());
        let short = base64::engine::general_purpose::STANDARD.encode(P256_SPKI_PREFIX);
        assert!(parse_reset_key(&short).is_none());
    }

    #[tokio::test]
    async fn the_phones_signature_sets_a_new_pin_and_nothing_else_does() {
        let state = state();
        let (pair, encoded) = phone_key();
        let key = parse_reset_key(&encoded).unwrap();
        state
            .db
            .with_conn(|c| {
                app_lock::set_pin(c, "2580", chrono::Utc::now())?;
                app_lock::set_reset_key(c, &key)
            })
            .unwrap();
        let old = state.unlocks.issue(Instant::now());

        // Another key's signature is refused, and the challenge is spent by the try.
        let (stranger, _) = phone_key();
        let c = challenge(&state).await;
        let res = reset_handler(State(state.clone()), reset(&c, sign(&stranger, &c), "1357")).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let res = reset_handler(State(state.clone()), reset(&c, sign(&pair, &c), "1357")).await;
        assert_eq!(
            res.status(),
            StatusCode::FORBIDDEN,
            "a challenge is good for one try"
        );

        // A signature over a different challenge does not carry over.
        let c = challenge(&state).await;
        let res = reset_handler(
            State(state.clone()),
            reset(&c, sign(&pair, "other"), "1357"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let c = challenge(&state).await;
        let res = reset_handler(State(state.clone()), reset(&c, sign(&pair, &c), "1357")).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(body(res).await["unlock"].is_string());
        assert!(
            !state.unlocks.touch(&old, Instant::now()),
            "old unlocks end"
        );
        let check = state
            .db
            .with_conn(|c| app_lock::check(c, "1357", chrono::Utc::now()))
            .unwrap();
        assert_eq!(check, app_lock::Check::Right);
    }

    /// A key and signature made by the JVM's `SHA256withECDSA` and `PublicKey.getEncoded()`, the same
    /// providers the Android app uses, so the two ends agree on the encodings.
    /// What the JVM signed, after the reset prefix.
    const JAVA_CHALLENGE: &str = "0123456789abcdef";

    #[test]
    fn a_java_signature_verifies() {
        let key = parse_reset_key(
            "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEXPmt9iElIhS3iZBvO6goWBZ2q30tbDnN/Hxe6YOnCP3kqy3DT0UfKtZTaR0ldrE0I6pessBayKPW+rs749xuTA==",
        )
        .unwrap();
        let sig = b64("MEUCIQCeQQ4FUztKq1lpJNQeO2VcLqW3vO8Lnh+73xPXJLmU0gIgagaZ52tHitZSsOofrPz/AdGoSVS5rfvFipzAmKLOQpI=").unwrap();
        assert!(verify(&key, JAVA_CHALLENGE, &sig));
        assert!(!verify(&key, &format!("{JAVA_CHALLENGE}0"), &sig));
    }

    #[tokio::test]
    async fn no_key_no_challenge() {
        let state = state();
        state
            .db
            .with_conn(|c| app_lock::set_pin(c, "2580", chrono::Utc::now()))
            .unwrap();
        let res = challenge_handler(State(state)).await;
        assert_eq!(res.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn an_old_challenge_is_refused() {
        let state = state();
        let then = Instant::now();
        *state.unlocks.challenge.lock().unwrap() = Some(("c".into(), then));
        assert!(!take_challenge(&state, "c", then + CHALLENGE_TTL));
        *state.unlocks.challenge.lock().unwrap() = Some(("c".into(), then));
        assert!(take_challenge(&state, "c", then + Duration::from_secs(1)));
    }
}
