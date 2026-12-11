use async_trait::async_trait;
use workbench_core::{customer::CustomerTranslation, ports::CustomerTranslator, Error, Result};

#[derive(Default)]
pub struct PassthroughCustomerTranslator;

#[async_trait]
impl CustomerTranslator for PassthroughCustomerTranslator {
    async fn translate(
        &self,
        strings: &[String],
        source_language: &str,
        _target_language: &str,
    ) -> Result<CustomerTranslation> {
        if source_language != "en" {
            return Err(Error::InvalidRequest(
                "customer sheet source language must be en".into(),
            ));
        }
        Ok(CustomerTranslation {
            strings: strings.to_vec(),
            language_tag: "en".into(),
            passthrough: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn passthrough_keeps_source_text_and_language() {
        let source = vec!["Hello <b>customer</b>".into()];
        let result = PassthroughCustomerTranslator
            .translate(&source, "en", "de")
            .await
            .unwrap();
        assert_eq!(result.strings, source);
        assert_eq!(result.language_tag, "en");
        assert!(result.passthrough);
    }
}
