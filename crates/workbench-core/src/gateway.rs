use crate::{domain::Stage, Error, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use std::fmt;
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
    fn issue(&self, claims: AttemptCredentialClaims) -> Result<String>;
    fn verify(&self, token: &str, now: i64) -> Result<AttemptCredentialClaims>;
}

#[derive(Clone)]
pub struct HmacAttemptCredentialVerifier {
    secret: Vec<u8>,
}

impl HmacAttemptCredentialVerifier {
    pub fn new(secret: impl Into<Vec<u8>>) -> Result<Self> {
        let secret = secret.into();
        if secret.len() < 32 {
            return Err(Error::Config(
                "model gateway signing secret must contain at least 32 bytes".into(),
            ));
        }
        Ok(Self { secret })
    }

    pub fn validate_scope(
        claims: AttemptCredentialClaims,
        expected: AttemptScope,
        stage: Stage,
        now: i64,
    ) -> Result<()> {
        if claims.exp <= now || claims.scope() != expected || stage.is_terminal() {
            return Err(invalid_credential());
        }
        Ok(())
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
    fn issue(&self, claims: AttemptCredentialClaims) -> Result<String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| invalid_credential())?
            .as_secs() as i64;
        if claims.exp <= now || claims.exp > now + 300 {
            return Err(invalid_credential());
        }
        let payload = serde_json::to_vec(&claims)
            .map_err(|_| Error::Auth("could not issue attempt credential".into()))?;
        let encoded = URL_SAFE_NO_PAD.encode(payload);
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.secret)
            .map_err(|_| Error::Config("invalid model gateway signing secret".into()))?;
        mac.update(encoded.as_bytes());
        Ok(format!(
            "{encoded}.{}",
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        ))
    }

    fn verify(&self, token: &str, now: i64) -> Result<AttemptCredentialClaims> {
        let (payload, signature) = token.split_once('.').ok_or_else(invalid_credential)?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| invalid_credential())?;
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.secret).map_err(|_| invalid_credential())?;
        mac.update(payload.as_bytes());
        mac.verify_slice(&signature)
            .map_err(|_| invalid_credential())?;
        let claims: AttemptCredentialClaims = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(payload)
                .map_err(|_| invalid_credential())?,
        )
        .map_err(|_| invalid_credential())?;
        if claims.exp <= now {
            return Err(invalid_credential());
        }
        Ok(claims)
    }
}

#[async_trait]
pub trait ModelGateway: Send + Sync {
    async fn complete(&self, scope: AttemptScope, max_tokens: i64, request: Value)
        -> Result<Value>;
}

pub fn invalid_credential() -> Error {
    Error::Auth("invalid or expired attempt credential".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempt_scope_claims_round_trip_as_wire_data() {
        let claims = AttemptCredentialClaims::new(
            AttemptScope {
                attempt_id: Uuid::nil(),
                project_id: Uuid::from_u128(1),
                org_id: Uuid::from_u128(2),
            },
            1234,
        );
        let wire = serde_json::to_value(claims).unwrap();
        assert_eq!(wire["attempt"], Uuid::nil().to_string());
        assert_eq!(wire["project"], Uuid::from_u128(1).to_string());
        assert_eq!(wire["org"], Uuid::from_u128(2).to_string());
        assert_eq!(wire["exp"], 1234);
        assert_eq!(
            serde_json::from_value::<AttemptCredentialClaims>(wire).unwrap(),
            claims
        );
    }

    #[test]
    fn hmac_credentials_verify_scope_expiration_and_terminal_revocation() {
        let verifier = HmacAttemptCredentialVerifier::new(vec![7; 32]).unwrap();
        let scope = AttemptScope {
            attempt_id: Uuid::nil(),
            project_id: Uuid::from_u128(1),
            org_id: Uuid::from_u128(2),
        };
        let exp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + 20;
        let claims = AttemptCredentialClaims::new(scope, exp);
        let token = verifier.issue(claims).unwrap();
        assert_eq!(verifier.verify(&token, exp - 10).unwrap(), claims);
        assert!(verifier.verify(&token, exp).is_err());
        assert!(HmacAttemptCredentialVerifier::validate_scope(
            claims,
            scope,
            Stage::Generating,
            exp - 10,
        )
        .is_ok());
        assert!(HmacAttemptCredentialVerifier::validate_scope(
            claims,
            AttemptScope {
                project_id: Uuid::from_u128(3),
                ..scope
            },
            Stage::Generating,
            exp - 10,
        )
        .is_err());
        assert!(HmacAttemptCredentialVerifier::validate_scope(
            claims,
            AttemptScope {
                org_id: Uuid::from_u128(3),
                ..scope
            },
            Stage::Generating,
            exp - 10,
        )
        .is_err());
        assert!(HmacAttemptCredentialVerifier::validate_scope(
            claims,
            scope,
            Stage::Failed,
            exp - 10,
        )
        .is_err());
    }
}
