use std::{borrow::Cow, collections::BTreeMap};

use testcontainers::{
    core::{wait::HttpWaitStrategy, ContainerPort, ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "apache/iggy";
const TAG: &str = "0.10.0";
const DIGEST: &str = "sha256:176125a0580f526b0fee8b98ccf4ed5f77e243066183243d87282abce4851bf3";

/// Port of the TCP protocol, which the Iggy SDKs use by default.
pub const IGGY_TCP_PORT: ContainerPort = ContainerPort::Tcp(8090);
/// Port of the HTTP API.
pub const IGGY_HTTP_PORT: ContainerPort = ContainerPort::Tcp(3000);

/// Module to work with [`Apache Iggy`] inside of tests.
///
/// Starts a single server based on the official [`Iggy docker image`], pinned by
/// its multi-platform digest. The root user is `iggy` with the password `iggy`.
///
/// Iggy uses `io_uring`, so the container needs settings that a module cannot set
/// by itself:
///
/// - `with_security_opt("seccomp=unconfined")`, because the default seccomp profile
///   of Docker blocks the `io_uring` system calls. The server does not start without it.
/// - `with_ulimit("memlock", -1, Some(-1))`, because `io_uring` locks memory. The
///   server does not start if Docker sets a low limit, for example 64 KiB.
///
/// # Example
/// ```
/// use testcontainers_modules::{
///     iggy::{Iggy, IGGY_TCP_PORT},
///     testcontainers::{runners::AsyncRunner, ImageExt},
/// };
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let container = Iggy::default()
///     .with_security_opt("seccomp=unconfined")
///     .with_ulimit("memlock", -1, Some(-1))
///     .start()
///     .await?;
/// let host = container.get_host().await?;
/// let port = container.get_host_port_ipv4(IGGY_TCP_PORT).await?;
///
/// let connection_string = format!("iggy://iggy:iggy@{host}:{port}");
/// # Ok(())
/// # }
/// ```
///
/// [`Apache Iggy`]: https://iggy.apache.org
/// [`Iggy docker image`]: https://hub.docker.com/r/apache/iggy
#[derive(Debug, Clone)]
pub struct Iggy {
    env_vars: BTreeMap<String, String>,
}

impl Iggy {
    /// Sets the name of the root user.
    pub fn with_username(self, username: impl Into<String>) -> Self {
        self.with_env("IGGY_ROOT_USERNAME", username)
    }

    /// Sets the password of the root user.
    pub fn with_password(self, password: impl Into<String>) -> Self {
        self.with_env("IGGY_ROOT_PASSWORD", password)
    }

    fn with_env(mut self, name: &str, value: impl Into<String>) -> Self {
        self.env_vars.insert(name.to_owned(), value.into());
        self
    }
}

impl Default for Iggy {
    fn default() -> Self {
        Self {
            env_vars: BTreeMap::new(),
        }
        .with_username("iggy")
        .with_password("iggy")
        // Iggy listens on the loopback interface by default.
        .with_env("IGGY_TCP_ADDRESS", "0.0.0.0:8090")
        .with_env("IGGY_HTTP_ADDRESS", "0.0.0.0:3000")
        // Iggy does not start on a wildcard address without an advertised one.
        // Clients of a single server keep using the address they connected to.
        .with_env("IGGY_NODE_ADVERTISED_ADDRESS", "127.0.0.1")
    }
}

impl Image for Iggy {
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
        // The HTTP listener starts after the TCP one.
        vec![WaitFor::http(
            HttpWaitStrategy::new("/ping")
                .with_port(IGGY_HTTP_PORT)
                .with_expected_status_code(200_u16),
        )]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        &self.env_vars
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[IGGY_TCP_PORT, IGGY_HTTP_PORT]
    }
}

#[cfg(test)]
mod tests {
    use iggy::prelude::*;
    use testcontainers::{runners::AsyncRunner, ContainerAsync, ContainerRequest, ImageExt};

    use super::{Iggy, IGGY_HTTP_PORT, IGGY_TCP_PORT};

    fn request(image: Iggy) -> ContainerRequest<Iggy> {
        image
            .with_security_opt("seccomp=unconfined")
            .with_ulimit("memlock", -1, Some(-1))
    }

    async fn connect(
        container: &ContainerAsync<Iggy>,
        credentials: &str,
    ) -> Result<IggyClient, Box<dyn std::error::Error>> {
        let host = container.get_host().await?;
        let port = container.get_host_port_ipv4(IGGY_TCP_PORT).await?;
        let client =
            IggyClient::from_connection_string(&format!("iggy://{credentials}@{host}:{port}"))?;
        client.connect().await?;
        Ok(client)
    }

    #[tokio::test]
    async fn sends_and_polls_messages() -> Result<(), Box<dyn std::error::Error>> {
        let container = request(Iggy::default()).start().await?;
        let client = connect(&container, "iggy:iggy").await?;

        let stream = Identifier::named("shop")?;
        let topic = Identifier::named("orders")?;
        client
            .create_stream("shop", &StreamCreateOptions::default())
            .await?;
        client
            .create_topic(&stream, "orders", &TopicCreateOptions::default())
            .await?;

        let mut messages = vec!["first".parse()?, "second".parse()?];
        client
            .send_messages(
                &stream,
                &topic,
                &Partitioning::partition_id(0),
                &mut messages,
            )
            .await?;
        let polled = client
            .poll_messages(
                &stream,
                &topic,
                0,
                &Consumer::default(),
                &PollingStrategy::offset(0),
                PollOptions::default(),
            )
            .await?;

        let payloads: Vec<_> = polled.messages.iter().map(|m| &m.payload[..]).collect();
        assert_eq!(payloads, [&b"first"[..], &b"second"[..]]);
        Ok(())
    }

    #[tokio::test]
    async fn uses_custom_credentials() -> Result<(), Box<dyn std::error::Error>> {
        let image = Iggy::default()
            .with_username("admin")
            .with_password("secret-password");
        let container = request(image).start().await?;
        let host = container.get_host().await?;
        let port = container.get_host_port_ipv4(IGGY_HTTP_PORT).await?;
        let url = format!("http://{host}:{port}/users/login");

        let login = |username: &'static str, password: &'static str| {
            reqwest::Client::new()
                .post(&url)
                .json(&serde_json::json!({ "username": username, "password": password }))
                .send()
        };
        assert!(login("admin", "secret-password")
            .await?
            .status()
            .is_success());
        assert!(login("iggy", "iggy").await?.status().is_client_error());
        Ok(())
    }
}
