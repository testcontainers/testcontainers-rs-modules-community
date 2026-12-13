use std::{borrow::Cow, collections::BTreeMap};

use testcontainers::{
    core::{wait::HttpWaitStrategy, ContainerPort, ImageSelection, WaitFor},
    Image,
};

const DEFAULT_IMAGE_NAME: &str = "quay.io/openbao/openbao";
const DEFAULT_IMAGE_TAG: &str = "2.5.5";
const DEFAULT_IMAGE_DIGEST: &str =
    "sha256:6150c4a6b62067db6141c8da7a6a6b5763f4f47c315343d0c848b40fecdfd452";
const API_PORT: ContainerPort = ContainerPort::Tcp(8200);

/// Module to work with [`OpenBao`] inside of tests.
///
/// Starts an in-memory dev server with root token `root`, using the official
/// [`OpenBao container image`] at version 2.5.5 pinned by its multi-platform digest.
///
/// # Example
/// ```
/// use testcontainers_modules::{openbao::OpenBao, testcontainers::runners::AsyncRunner};
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let openbao = OpenBao::default().start().await?;
/// let endpoint = format!("http://{}", openbao.get_endpoint(8200).await?);
///
/// // Connect to endpoint with token "root".
/// # Ok(())
/// # }
/// ```
///
/// [`OpenBao`]: https://github.com/openbao/openbao
/// [`OpenBao container image`]: https://quay.io/openbao/openbao
/// [`OpenBao commands`]: https://openbao.org/docs/commands/
#[derive(Debug, Clone)]
pub struct OpenBao {
    env_vars: BTreeMap<String, String>,
}

impl Default for OpenBao {
    fn default() -> Self {
        let mut env_vars = BTreeMap::new();
        env_vars.insert("BAO_DEV_ROOT_TOKEN_ID".to_string(), "root".to_string());
        Self { env_vars }
    }
}

impl Image for OpenBao {
    fn name(&self) -> &str {
        DEFAULT_IMAGE_NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::TagAndDigest {
            tag: DEFAULT_IMAGE_TAG.into(),
            digest: DEFAULT_IMAGE_DIGEST.into(),
        }
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[API_PORT]
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        let http_strategy = HttpWaitStrategy::new("/v1/sys/health")
            .with_port(API_PORT)
            .with_response_matcher(|resp| resp.status().as_u16() == 200);
        vec![WaitFor::http(http_strategy)]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        &self.env_vars
    }
}

#[cfg(test)]
mod tests {
    use serde::{Deserialize, Serialize};
    use vaultrs::{
        client::{VaultClient, VaultClientSettingsBuilder},
        kv2,
    };

    use super::*;
    use crate::testcontainers::runners::AsyncRunner;

    // Create and read secrets
    #[derive(Debug, Deserialize, Serialize)]
    struct MySecret {
        key: String,
        password: String,
    }

    #[tokio::test]
    async fn openbao_secret_set_and_read() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let openbao = OpenBao::default().start().await?;
        let endpoint = format!("http://{}", openbao.get_endpoint(API_PORT).await?);

        // Create a client
        let client = VaultClient::new(
            VaultClientSettingsBuilder::default()
                .address(endpoint)
                .token("root")
                .timeout(Some(std::time::Duration::from_secs(10)))
                .build()?,
        )?;

        let secret = MySecret {
            key: "super".to_string(),
            password: "secret".to_string(),
        };
        kv2::set(&client, "secret", "mysecret", &secret).await?;

        let secret: MySecret = kv2::read(&client, "secret", "mysecret").await?;
        assert_eq!(secret.key, "super");
        assert_eq!(secret.password, "secret");
        Ok(())
    }
}
