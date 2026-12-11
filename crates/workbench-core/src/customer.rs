use crate::{Error, Result};
use base64::Engine;
use chrono::{DateTime, TimeZone, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

#[derive(Clone, PartialEq, Eq)]
pub struct CustomerLinkToken(String);

impl CustomerLinkToken {
    /// Exposes the token for a one-time response to the caller.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CustomerLinkToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CustomerLinkToken([REDACTED])")
    }
}

#[derive(Clone)]
pub struct CustomerLinkService {
    secret: Vec<u8>,
}

impl CustomerLinkService {
    /// Builds a signer from the required `WORKBENCH_CUSTOMER_LINK_SECRET` value.
    pub fn from_secret(secret: impl AsRef<[u8]>) -> Result<Self> {
        let secret = secret.as_ref();
        if secret.len() < 32 {
            return Err(Error::Config(
                "WORKBENCH_CUSTOMER_LINK_SECRET must contain at least 32 bytes".into(),
            ));
        }
        Ok(Self {
            secret: secret.to_vec(),
        })
    }

    pub fn from_env() -> Result<Self> {
        let secret = std::env::var("WORKBENCH_CUSTOMER_LINK_SECRET")
            .map_err(|_| Error::Config("WORKBENCH_CUSTOMER_LINK_SECRET is required".into()))?;
        Self::from_secret(secret)
    }

    /// Creates a URL-safe bearer token scoped to one sheet and its expiry.
    pub fn issue(&self, sheet_id: Uuid, expires_at: DateTime<Utc>) -> CustomerLinkToken {
        let nonce = Uuid::new_v4();
        let payload = format!("{sheet_id}.{}.{}", expires_at.timestamp(), nonce);
        let mut mac =
            <HmacSha256 as KeyInit>::new_from_slice(&self.secret).expect("validated HMAC key");
        mac.update(payload.as_bytes());
        let signature =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        CustomerLinkToken(format!("{payload}.{signature}"))
    }

    /// Verifies the signature and expiry, returning the token's sheet scope.
    pub fn verify(&self, token: &str, now: DateTime<Utc>) -> Result<(Uuid, DateTime<Utc>)> {
        let mut parts = token.split('.');
        let sheet = parts.next();
        let expires = parts.next();
        let nonce = parts.next();
        let signature = parts.next();
        if parts.next().is_some() {
            return Err(Error::WorkItemNotFound(Uuid::nil()));
        }
        let (Some(sheet), Some(expires), Some(nonce), Some(signature)) =
            (sheet, expires, nonce, signature)
        else {
            return Err(Error::WorkItemNotFound(Uuid::nil()));
        };
        let sheet_id = Uuid::parse_str(sheet).map_err(|_| Error::WorkItemNotFound(Uuid::nil()))?;
        let expires_at = expires
            .parse::<i64>()
            .ok()
            .and_then(|seconds| Utc.timestamp_opt(seconds, 0).single())
            .ok_or(Error::WorkItemNotFound(Uuid::nil()))?;
        Uuid::parse_str(nonce).map_err(|_| Error::WorkItemNotFound(Uuid::nil()))?;
        let payload = format!("{sheet}.{expires}.{nonce}");
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| Error::WorkItemNotFound(Uuid::nil()))?;
        let mut mac =
            <HmacSha256 as KeyInit>::new_from_slice(&self.secret).expect("validated HMAC key");
        mac.update(payload.as_bytes());
        mac.verify_slice(&signature)
            .map_err(|_| Error::WorkItemNotFound(Uuid::nil()))?;
        if expires_at <= now {
            return Err(Error::WorkItemNotFound(Uuid::nil()));
        }
        Ok((sheet_id, expires_at))
    }

    /// Returns the storage digest for a bearer token without retaining the token.
    pub fn digest(token: &str) -> String {
        Sha256::digest(token.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
/// A translation result labeled with the language of its returned strings.
pub struct CustomerTranslation {
    pub strings: Vec<String>,
    pub language_tag: String,
    pub passthrough: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_links_reject_tampering_expiry_and_other_sheets() {
        let service = CustomerLinkService::from_secret([7; 32]).unwrap();
        let now = Utc::now();
        let token = service.issue(Uuid::new_v4(), now + chrono::Duration::days(7));
        let (id, _) = service.verify(token.as_str(), now).unwrap();
        assert_ne!(id, Uuid::nil());
        assert!(service
            .verify(&token.as_str().replace(".", "x"), now)
            .is_err());
        let token_for_other_sheet = format!("{}{}", Uuid::new_v4(), &token.as_str()[36..]);
        assert!(service.verify(&token_for_other_sheet, now).is_err());
        assert!(service
            .verify(token.as_str(), now + chrono::Duration::days(8))
            .is_err());
        assert_eq!(format!("{token:?}"), "CustomerLinkToken([REDACTED])");
        assert!(!format!("{token:?}").contains(token.as_str()));
    }
}
