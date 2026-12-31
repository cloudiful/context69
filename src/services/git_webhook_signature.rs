//! GitHub webhook signature verification for the provider ingress (issue #681
//! work unit 4B1).
//!
//! GitHub signs a delivery with HMAC-SHA256 over the exact raw request body and
//! sends the digest in `X-Hub-Signature-256` as `sha256=<64 lowercase hex>`. The
//! check has to run on the bytes exactly as they arrived — any re-serialization
//! of a parsed body changes them — so this module takes `&[u8]` and never sees a
//! parsed value.
//!
//! Two properties matter and neither is optional:
//!
//! * **Constant-time comparison.** The supplied digest is compared through
//!   [`Mac::verify_slice`], which folds the difference over the whole tag with a
//!   constant-time primitive rather than short-circuiting on the first differing
//!   byte. A byte-by-byte `==` would leak how much of a guessed signature is
//!   correct.
//! * **Bounded inputs.** The header value, the delivery id, and the body all
//!   have a fixed maximum before any cryptographic work, so an unauthenticated
//!   caller cannot force unbounded allocation or a long parse.
//!
//! Nothing here returns a reason: a missing, malformed, or mismatched signature
//! is one boolean, so a caller cannot turn it into a distinguishing message. The
//! signing secret is never logged or formatted, and the computed digest is
//! compared in place rather than stored.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// Longest accepted `X-Hub-Signature-256` value: the `sha256=` prefix plus 64
/// hexadecimal characters. GitHub sends nothing longer, so a longer value is
/// refused before it is parsed.
pub const MAX_GIT_WEBHOOK_SIGNATURE_CHARS: usize = "sha256=".len() + 64;

/// Longest accepted provider delivery id. GitHub sends a UUID; the column that
/// stores it is unbounded, so the bound lives at this boundary instead.
pub const MAX_GIT_WEBHOOK_DELIVERY_ID_CHARS: usize = 128;

/// Longest accepted `{external_hook_id}` path segment.
pub const MAX_GIT_WEBHOOK_HOOK_ID_CHARS: usize = 255;

/// Largest raw webhook body this ingress reads. The slice records idempotency
/// only and never parses the event, so the bound is deliberately smaller than a
/// provider's own payload ceiling.
pub const MAX_GIT_WEBHOOK_BODY_BYTES: usize = 1024 * 1024;

type HmacSha256 = Hmac<Sha256>;

/// One recognized SHA-256 signature carrier.
///
/// Forgejo and Gitea send raw lowercase hex in their own header; GitHub and
/// Forgejo's `X-Hub-Signature-256` alias carry the `sha256=` prefixed form. Both
/// are the same HMAC over the exact request body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureCarrier<'a> {
    RawHex(&'a str),
    HubSha256(&'a str),
}

/// Verifies every recognized SHA-256 carrier against one HMAC computation.
///
/// The policy is deliberately strict: at least one carrier must be present,
/// every present carrier must parse as a 32-byte digest, every value must match
/// the body under `signing_secret`, and an empty or prefix-only value is a
/// rejection even when another alias is valid. That rejects Forgejo's unsigned
/// header set (`X-Forgejo-Signature: ""`, `X-Hub-Signature-256: "sha256="`) and
/// never lets a conflicting alias win by ordering. SHA-1 is not a carrier here.
pub fn verify_sha256_carriers(
    signing_secret: &[u8],
    body: &[u8],
    carriers: &[SignatureCarrier<'_>],
) -> bool {
    if carriers.is_empty() {
        return false;
    }
    let Ok(mut mac) = HmacSha256::new_from_slice(signing_secret) else {
        return false;
    };
    mac.update(body);
    for carrier in carriers {
        let expected = match carrier {
            SignatureCarrier::RawHex(value) => parse_raw_hex_signature(value),
            SignatureCarrier::HubSha256(value) => parse_github_signature(value),
        };
        let Some(expected) = expected else {
            return false;
        };
        if mac.clone().verify_slice(&expected).is_err() {
            return false;
        }
    }
    true
}

/// Parses a raw 64-character hex HMAC-SHA256 value with no algorithm prefix.
pub fn parse_raw_hex_signature(header: &str) -> Option<[u8; 32]> {
    if header.len() != 64 {
        return None;
    }
    decode_hex_32(header)
}

/// Verifies a GitHub `sha256=` signature over the exact raw body bytes with
/// constant-time comparison.
///
/// Returns `false` for a missing, oversized, non-`sha256=`, non-hex, or
/// mismatched value; the caller cannot tell which from the result.
pub fn verify_github_signature(signing_secret: &[u8], body: &[u8], signature_header: &str) -> bool {
    let Some(expected) = parse_github_signature(signature_header) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(signing_secret) else {
        return false;
    };
    mac.update(body);
    // `verify_slice` compares in constant time and rejects a wrong length.
    mac.verify_slice(&expected).is_ok()
}

/// Parses the `sha256=<64 hex>` form into the raw digest.
///
/// `None` for any other shape, so a caller cannot accidentally compare a
/// prefix, a truncated digest, or a different algorithm.
pub fn parse_github_signature(header: &str) -> Option<[u8; 32]> {
    if header.len() > MAX_GIT_WEBHOOK_SIGNATURE_CHARS {
        return None;
    }
    decode_hex_32(header.strip_prefix("sha256=")?)
}

/// Whether a header value could name a delivery: non-empty and within the bound.
pub fn is_valid_delivery_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_GIT_WEBHOOK_DELIVERY_ID_CHARS
}

/// Whether a path segment could name a hook: non-empty and within the bound.
pub fn is_valid_hook_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_GIT_WEBHOOK_HOOK_ID_CHARS
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut digest = [0_u8; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        let high = hex_nibble(hex.as_bytes()[index * 2])?;
        let low = hex_nibble(hex.as_bytes()[index * 2 + 1])?;
        *byte = (high << 4) | low;
    }
    Some(digest)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
