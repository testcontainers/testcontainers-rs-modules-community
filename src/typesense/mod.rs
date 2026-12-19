use std::borrow::Cow;

use testcontainers::{
    core::{wait::HttpWaitStrategy, ContainerPort, ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "typesense/typesense";
const TAG: &str = "30.2";
const DIGEST: &str = "sha256:610f2d34b1f93d00762869da2c67736775e5798d19a2c8b91b014b8a0cc1e110";
const DEFAULT_API_KEY: &str = "test-api-key";

/// Port of the Typesense HTTP API.
///
/// Read the mapped host port with `get_host_port_ipv4(TYPESENSE_PORT)` on the started container.
pub const TYPESENSE_PORT: ContainerPort = ContainerPort::Tcp(8108);

/// Module to work with [`Typesense`] inside of tests.
///
/// Starts a single Typesense node based on the official [`Typesense docker image`]. Typesense
/// requires an API key and a data directory to start; this module sets both (the key defaults to
/// `test-api-key`, see [`Typesense::with_api_key`]) and waits until `GET /health` answers `200`.
///
/// # Example
/// ```
/// use testcontainers_modules::{
///     testcontainers::runners::SyncRunner,
///     typesense::{self, Typesense},
/// };
///
/// let node = Typesense::default().with_api_key("my-key").start().unwrap();
/// let url = format!(
///     "http://{}:{}",
///     node.get_host().unwrap(),
///     node.get_host_port_ipv4(typesense::TYPESENSE_PORT).unwrap()
/// );
/// // send requests to `url` with the header `X-TYPESENSE-API-KEY: my-key`
/// ```
///
/// [`Typesense`]: https://typesense.org/
/// [`Typesense docker image`]: https://hub.docker.com/r/typesense/typesense
#[derive(Debug, Clone)]
pub struct Typesense {
    api_key: String,
}

impl Typesense {
    /// Sets the bootstrap admin API key (`TYPESENSE_API_KEY`).
    ///
    /// Default is `test-api-key`.
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = api_key.into();
        self
    }

    /// Returns the API key the node was configured with.
    pub fn api_key(&self) -> &str {
        &self.api_key
    }
}

impl Default for Typesense {
    fn default() -> Self {
        Self {
            api_key: DEFAULT_API_KEY.to_owned(),
        }
    }
}

impl Image for Typesense {
    fn name(&self) -> &str {
        NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::TagAndDigest {
            tag: TAG.into(),
            digest: DIGEST.into(),
        }
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::http(
            HttpWaitStrategy::new("/health")
                .with_port(TYPESENSE_PORT)
                .with_expected_status_code(200_u16),
        )]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        [
            ("TYPESENSE_API_KEY", self.api_key.as_str()),
            ("TYPESENSE_DATA_DIR", "/tmp"),
        ]
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[TYPESENSE_PORT]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use testcontainers::runners::AsyncRunner;

    use super::*;

    const HEADER: &str = "X-TYPESENSE-API-KEY";

    #[tokio::test]
    async fn typesense_index_and_search() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = Typesense::default().start().await?;
        let url = format!(
            "http://{}:{}",
            node.get_host().await?,
            node.get_host_port_ipv4(TYPESENSE_PORT).await?
        );
        let client = reqwest::Client::new();

        client
            .post(format!("{url}/collections"))
            .header(HEADER, DEFAULT_API_KEY)
            .json(&json!({
                "name": "books",
                "fields": [{ "name": "title", "type": "string" }]
            }))
            .send()
            .await?
            .error_for_status()?;

        client
            .post(format!("{url}/collections/books/documents"))
            .header(HEADER, DEFAULT_API_KEY)
            .json(&json!({ "id": "1", "title": "The Hobbit" }))
            .send()
            .await?
            .error_for_status()?;

        let result: Value = client
            .get(format!(
                "{url}/collections/books/documents/search?q=hobbit&query_by=title"
            ))
            .header(HEADER, DEFAULT_API_KEY)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        assert_eq!(result["found"], 1);
        assert_eq!(result["hits"][0]["document"]["title"], "The Hobbit");
        Ok(())
    }

    #[tokio::test]
    async fn typesense_custom_api_key() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let image = Typesense::default().with_api_key("custom-key");
        assert_eq!(image.api_key(), "custom-key");

        let node = image.start().await?;
        let url = format!(
            "http://{}:{}/collections",
            node.get_host().await?,
            node.get_host_port_ipv4(TYPESENSE_PORT).await?
        );
        let client = reqwest::Client::new();

        let ok = client.get(&url).header(HEADER, "custom-key").send().await?;
        assert_eq!(ok.status(), reqwest::StatusCode::OK);

        let denied = client
            .get(&url)
            .header(HEADER, DEFAULT_API_KEY)
            .send()
            .await?;
        assert_eq!(denied.status(), reqwest::StatusCode::UNAUTHORIZED);
        Ok(())
    }
}
