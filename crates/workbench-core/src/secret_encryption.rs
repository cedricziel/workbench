use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use std::fmt;
use zeroize::Zeroize;

const ENVELOPE_VERSION: u8 = 1;
const NONCE_LENGTH: usize = 24;

/// A configured XChaCha20-Poly1305 key. Its contents are never formatted.
pub struct SecretEncryptionKey([u8; 32]);

impl SecretEncryptionKey {
    pub fn from_lookup(configured: bool, value: Option<&str>) -> crate::Result<Option<Self>> {
        if !configured {
            return Ok(None);
        }
        let value = value.ok_or_else(|| {
            crate::Error::Config(
                "WORKBENCH_SECRET_ENCRYPTION_KEY is required when managed services are configured"
                    .into(),
            )
        })?;
        Self::from_base64(value).map(Some)
    }

    pub fn from_base64(encoded: &str) -> crate::Result<Self> {
        let decoded = STANDARD.decode(encoded).map_err(|_| {
            crate::Error::Config("WORKBENCH_SECRET_ENCRYPTION_KEY must be base64".into())
        })?;
        let key: [u8; 32] = decoded.try_into().map_err(|_| {
            crate::Error::Config(
                "WORKBENCH_SECRET_ENCRYPTION_KEY must decode to exactly 32 bytes".into(),
            )
        })?;
        Ok(Self(key))
    }

    pub fn from_env(configured: bool) -> crate::Result<Option<Self>> {
        match std::env::var(crate::config::SECRET_ENCRYPTION_KEY_ENV) {
            Ok(value) => Self::from_lookup(configured, Some(&value)),
            Err(std::env::VarError::NotPresent) => Self::from_lookup(configured, None),
            Err(std::env::VarError::NotUnicode(_)) if !configured => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => Err(crate::Error::Config(
                "WORKBENCH_SECRET_ENCRYPTION_KEY must be valid Unicode base64".into(),
            )),
        }
    }

    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Drop for SecretEncryptionKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretEncryptionKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretEncryptionKey([REDACTED])")
    }
}

/// Plaintext held for a secret write or deployment resolution.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretValue([REDACTED])")
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Encrypts provider credentials with associated data tied to one immutable
/// service binding identity.
pub fn encrypt_service_credentials(
    key: &SecretEncryptionKey,
    identity: &crate::ports::DeploymentIdentity,
    name: &str,
    kind: crate::ServiceKind,
    value: &SecretValue,
) -> crate::Result<Vec<u8>> {
    encrypt(
        key,
        &service_binding_aad(identity, name, kind),
        value.expose().as_bytes(),
    )
}

pub fn decrypt_service_credentials(
    key: &SecretEncryptionKey,
    identity: &crate::ports::DeploymentIdentity,
    name: &str,
    kind: crate::ServiceKind,
    envelope: &[u8],
) -> crate::Result<SecretValue> {
    let plaintext = decrypt(key, &service_binding_aad(identity, name, kind), envelope)?;
    let value = String::from_utf8(plaintext).map_err(|_| {
        crate::Error::Store("stored binding credentials are not valid UTF-8".into())
    })?;
    Ok(SecretValue::new(value))
}

fn service_binding_aad(
    identity: &crate::ports::DeploymentIdentity,
    name: &str,
    kind: crate::ServiceKind,
) -> Vec<u8> {
    let (environment, org_id, project_id, attempt_id) = match identity {
        crate::ports::DeploymentIdentity::Production { org_id, project_id } => {
            ("production", org_id, project_id, None)
        }
        crate::ports::DeploymentIdentity::Preview {
            org_id,
            project_id,
            attempt_id,
        } => ("preview", org_id, project_id, Some(attempt_id)),
    };
    let kind = match kind {
        crate::ServiceKind::Postgres => "postgres",
        crate::ServiceKind::ObjectStorage => "object-storage",
    };
    format!(
        "workbench-service-v1|{org_id}|{project_id}|{environment}|{}|{name}|{kind}",
        attempt_id.map_or_else(|| "-".to_string(), ToString::to_string)
    )
    .into_bytes()
}

/// Encrypts a value into a version byte, 24-byte random nonce, and AEAD payload.
pub(crate) fn encrypt(
    key: &SecretEncryptionKey,
    aad: &[u8],
    plaintext: &[u8],
) -> crate::Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key.bytes()));
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ciphertext = cipher
        .encrypt(
            &nonce,
            chacha20poly1305::aead::Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| crate::Error::Store("secret encryption failed".into()))?;
    let mut envelope = Vec::with_capacity(1 + NONCE_LENGTH + ciphertext.len());
    envelope.push(ENVELOPE_VERSION);
    envelope.extend_from_slice(&nonce);
    envelope.extend_from_slice(&ciphertext);
    Ok(envelope)
}

/// Decrypts only a supported envelope whose authenticated scope matches `aad`.
pub(crate) fn decrypt(
    key: &SecretEncryptionKey,
    aad: &[u8],
    envelope: &[u8],
) -> crate::Result<Vec<u8>> {
    if envelope.len() < 1 + NONCE_LENGTH + 16 || envelope[0] != ENVELOPE_VERSION {
        return Err(crate::Error::Store(
            "encrypted secret envelope is invalid".into(),
        ));
    }
    let nonce = XNonce::from_slice(&envelope[1..1 + NONCE_LENGTH]);
    let cipher = XChaCha20Poly1305::new(Key::from_slice(key.bytes()));
    cipher
        .decrypt(
            nonce,
            chacha20poly1305::aead::Payload {
                msg: &envelope[1 + NONCE_LENGTH..],
                aad,
            },
        )
        .map_err(|_| crate::Error::Store("encrypted secret authentication failed".into()))
}

#[cfg(test)]
mod tests {
    use super::{decrypt, encrypt, SecretEncryptionKey, SecretValue};

    #[test]
    fn key_requires_base64_for_exactly_32_bytes_and_redacts_debug() {
        assert!(SecretEncryptionKey::from_lookup(false, None)
            .unwrap()
            .is_none());
        assert!(SecretEncryptionKey::from_lookup(false, Some("invalid"))
            .unwrap()
            .is_none());
        assert!(SecretEncryptionKey::from_lookup(true, None).is_err());
        let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [7; 32],
        ))
        .unwrap();
        assert!(!format!("{key:?}").contains("BwcH"));
        assert!(SecretEncryptionKey::from_base64("not base64!").is_err());
        assert!(SecretEncryptionKey::from_base64("AQID").is_err());
    }

    #[test]
    fn envelope_round_trips_with_random_nonce_and_scope_authentication() {
        let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [9; 32],
        ))
        .unwrap();
        let first = encrypt(
            &key,
            b"org:one/project:two/name:PAYMENTS",
            b"marker-secret-value",
        )
        .unwrap();
        let second = encrypt(
            &key,
            b"org:one/project:two/name:PAYMENTS",
            b"marker-secret-value",
        )
        .unwrap();
        assert_ne!(first, second);
        assert_eq!(
            decrypt(&key, b"org:one/project:two/name:PAYMENTS", &first).unwrap(),
            b"marker-secret-value"
        );
        assert!(decrypt(&key, b"org:elsewhere/project:two/name:PAYMENTS", &first).is_err());
        let mut tampered = first;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(decrypt(&key, b"org:one/project:two/name:PAYMENTS", &tampered).is_err());
    }

    #[test]
    fn plaintext_debug_is_redacted() {
        let secret = SecretValue::new("marker-secret-value");
        assert_eq!(secret.expose(), "marker-secret-value");
        assert!(!format!("{secret:?}").contains("marker-secret-value"));
    }

    #[test]
    fn service_credential_envelope_binds_project_environment_attempt_name_and_kind() {
        let key = SecretEncryptionKey::from_base64(&base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [4; 32],
        ))
        .unwrap();
        let org_id = uuid::Uuid::new_v4();
        let project_id = uuid::Uuid::new_v4();
        let attempt_id = uuid::Uuid::new_v4();
        let production = crate::DeploymentIdentity::Production { org_id, project_id };
        let preview = crate::DeploymentIdentity::Preview {
            org_id,
            project_id,
            attempt_id,
        };
        let envelope = super::encrypt_service_credentials(
            &key,
            &production,
            "database",
            crate::ServiceKind::Postgres,
            &SecretValue::new("binding-secret"),
        )
        .unwrap();
        assert_eq!(
            super::decrypt_service_credentials(
                &key,
                &production,
                "database",
                crate::ServiceKind::Postgres,
                &envelope,
            )
            .unwrap()
            .expose(),
            "binding-secret"
        );
        assert!(super::decrypt_service_credentials(
            &key,
            &preview,
            "database",
            crate::ServiceKind::Postgres,
            &envelope,
        )
        .is_err());
        assert!(super::decrypt_service_credentials(
            &key,
            &production,
            "uploads",
            crate::ServiceKind::Postgres,
            &envelope,
        )
        .is_err());
    }
}
