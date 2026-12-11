use crate::{domain::Stage, Error, Result, Store};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptScope {
    pub attempt_id: Uuid,
    pub project_id: Uuid,
    pub org_id: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptCredentialClaims {
    pub attempt: Uuid,
    pub project: Uuid,
    pub org: Uuid,
    pub exp: i64,
}

impl AttemptCredentialClaims {
    pub fn new(scope: AttemptScope, exp: i64) -> Self {
        Self {
            attempt: scope.attempt_id,
            project: scope.project_id,
            org: scope.org_id,
            exp,
        }
    }

    pub fn scope(self) -> AttemptScope {
        AttemptScope {
            attempt_id: self.attempt,
            project_id: self.project,
            org_id: self.org,
        }
    }
}

pub trait AttemptCredentialVerifier: Send + Sync {
    /// Maximum token age accepted by this verifier.
    fn max_lifetime(&self) -> Duration;
    /// Issues a token when the claim expires within the configured maximum lifetime.
    fn issue(&self, claims: AttemptCredentialClaims, now: i64) -> Result<String>;
    /// Verifies the token MAC and rejects expired or overlong claims.
    fn verify(&self, token: &str, now: i64) -> Result<AttemptCredentialClaims>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedScope(AttemptScope);

impl VerifiedScope {
    /// Returns the attempt, project, and organization authorized by the gateway verifier.
    pub fn scope(self) -> AttemptScope {
        self.0
    }
}

#[derive(Clone)]
pub struct HmacAttemptCredentialVerifier {
    secret: Vec<u8>,
    max_lifetime: Duration,
}

impl HmacAttemptCredentialVerifier {
    pub fn new(secret: impl Into<Vec<u8>>) -> Result<Self> {
        Self::with_max_lifetime(secret, Duration::from_secs(300))
    }

    /// Builds a verifier that rejects credentials older than `max_lifetime`.
    pub fn with_max_lifetime(secret: impl Into<Vec<u8>>, max_lifetime: Duration) -> Result<Self> {
        let secret = secret.into();
        if secret.len() < 32 || max_lifetime.is_zero() {
            return Err(Error::Config(
                "model gateway signing secret must contain at least 32 bytes and credential lifetime must be positive".into(),
            ));
        }
        Ok(Self {
            secret,
            max_lifetime,
        })
    }

    /// Verifies a token and checks its attempt is generating under the claimed project and org.
    ///
    /// Returns an authentication error for an invalid, expired, missing, mismatched, or inactive
    /// attempt. Store failures are returned unchanged.
    pub async fn authorize(
        &self,
        token: &str,
        now: i64,
        store: &dyn Store,
    ) -> Result<VerifiedScope> {
        let claims = self.verify(token, now)?;
        let attempt = store
            .get_attempt(claims.attempt)
            .await?
            .ok_or_else(invalid_credential)?;
        let project = store
            .get_project(attempt.project_id)
            .await?
            .ok_or_else(invalid_credential)?;
        if attempt.stage != Stage::Generating
            || claims.project != attempt.project_id
            || claims.project != project.id
            || claims.org != project.org_id
        {
            return Err(invalid_credential());
        }
        Ok(VerifiedScope(claims.scope()))
    }
}

impl fmt::Debug for HmacAttemptCredentialVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HmacAttemptCredentialVerifier")
            .field("secret", &"<redacted>")
            .finish()
    }
}

impl AttemptCredentialVerifier for HmacAttemptCredentialVerifier {
    fn max_lifetime(&self) -> Duration {
        self.max_lifetime
    }

    fn issue(&self, claims: AttemptCredentialClaims, now: i64) -> Result<String> {
        let max_exp = now.saturating_add(self.max_lifetime.as_secs().min(i64::MAX as u64) as i64);
        if claims.exp <= now || claims.exp > max_exp {
            return Err(invalid_credential());
        }
        let payload = serde_json::to_vec(&claims)
            .map_err(|_| Error::Auth("could not issue attempt credential".into()))?;
        let encoded = URL_SAFE_NO_PAD.encode(payload);
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret)
            .map_err(|_| Error::Config("invalid model gateway signing secret".into()))?;
        mac.update(b"wb-gw-v1.");
        mac.update(encoded.as_bytes());
        Ok(format!(
            "{encoded}.{}",
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        ))
    }

    fn verify(&self, token: &str, now: i64) -> Result<AttemptCredentialClaims> {
        let (payload, signature) = token.split_once('.').ok_or_else(invalid_credential)?;
        if signature.contains('.') {
            return Err(invalid_credential());
        }
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| invalid_credential())?;
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.secret).map_err(|_| invalid_credential())?;
        mac.update(b"wb-gw-v1.");
        mac.update(payload.as_bytes());
        mac.verify_slice(&signature)
            .map_err(|_| invalid_credential())?;
        let claims: AttemptCredentialClaims = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| invalid_credential())?,
        )
        .map_err(|_| invalid_credential())?;
        let max_exp = now.saturating_add(self.max_lifetime.as_secs().min(i64::MAX as u64) as i64);
        if claims.exp <= now || claims.exp > max_exp {
            return Err(invalid_credential());
        }
        Ok(claims)
    }
}

pub fn invalid_credential() -> Error {
    Error::Auth("invalid or expired attempt credential".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000;

    #[test]
    fn attempt_scope_claims_round_trip_as_wire_data() {
        let claims = AttemptCredentialClaims::new(
            AttemptScope {
                attempt_id: Uuid::nil(),
                project_id: Uuid::from_u128(1),
                org_id: Uuid::from_u128(2),
            },
            NOW + 100,
        );
        let wire = serde_json::to_value(claims).unwrap();
        assert_eq!(wire["attempt"], Uuid::nil().to_string());
        assert_eq!(wire["project"], Uuid::from_u128(1).to_string());
        assert_eq!(wire["org"], Uuid::from_u128(2).to_string());
        assert_eq!(wire["exp"], NOW + 100);
        assert_eq!(
            serde_json::from_value::<AttemptCredentialClaims>(wire).unwrap(),
            claims
        );
    }

    #[test]
    fn hmac_credentials_verify_and_reject_invalid_tokens() {
        let verifier = HmacAttemptCredentialVerifier::new(vec![7; 32]).unwrap();
        let other_key = HmacAttemptCredentialVerifier::new(vec![8; 32]).unwrap();
        let scope = AttemptScope {
            attempt_id: Uuid::nil(),
            project_id: Uuid::from_u128(1),
            org_id: Uuid::from_u128(2),
        };
        let claims = AttemptCredentialClaims::new(scope, NOW + 100);
        let token = verifier.issue(claims, NOW).unwrap();
        assert_eq!(verifier.verify(&token, NOW).unwrap(), claims);
        assert!(verifier.verify(&token, NOW + 100).is_err());
        assert!(other_key.verify(&token, NOW).is_err());
        assert!(verifier.verify("bad.token.extra", NOW).is_err());
        assert!(verifier.verify("not-a-token", NOW).is_err());

        let (payload, signature) = token.split_once('.').unwrap();
        let mut tampered_signature = signature.to_owned();
        tampered_signature.replace_range(..1, if &signature[..1] == "A" { "B" } else { "A" });
        assert!(verifier
            .verify(&format!("{payload}.{tampered_signature}"), NOW)
            .is_err());
        assert!(verifier
            .verify(
                &format!("{}.{}", &payload[..payload.len() - 1], signature),
                NOW
            )
            .is_err());
        assert!(verifier
            .issue(AttemptCredentialClaims::new(scope, NOW + 301), NOW)
            .is_err());
    }

    #[test]
    fn configured_lifetime_accepts_the_sandbox_limit_and_startup_margin() {
        let verifier = HmacAttemptCredentialVerifier::with_max_lifetime(
            vec![7; 32],
            Duration::from_secs(crate::SANDBOX_CREDENTIAL_LIFETIME_SECS),
        )
        .unwrap();
        let claims = AttemptCredentialClaims::new(
            AttemptScope {
                attempt_id: Uuid::nil(),
                project_id: Uuid::from_u128(1),
                org_id: Uuid::from_u128(2),
            },
            NOW + crate::SANDBOX_CREDENTIAL_LIFETIME_SECS as i64,
        );
        let token = verifier.issue(claims, NOW).unwrap();
        assert_eq!(verifier.verify(&token, NOW).unwrap(), claims);
        assert!(verifier
            .issue(
                AttemptCredentialClaims::new(claims.scope(), claims.exp + 1),
                NOW
            )
            .is_err());
    }
}
