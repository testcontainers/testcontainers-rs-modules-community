use std::{borrow::Cow, fmt};

use testcontainers::{
    core::{wait::HttpWaitStrategy, ContainerPort, ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "rustfs/rustfs";
const TAG: &str = "1.0.7";
const DIGEST: &str = "sha256:69bd3c4d8d79b74723bfd68c9fbd9085155d4d4b44a5a136d87502f3075cc68c";

const API_PORT: ContainerPort = ContainerPort::Tcp(9000);
const CONSOLE_PORT: ContainerPort = ContainerPort::Tcp(9001);

const DEFAULT_ACCESS_KEY: &str = "rustfsadmin";
const DEFAULT_SECRET_KEY: &str = "rustfsadmin";
const DEFAULT_REGION: &str = "us-east-1";

/// The access key and secret key used by an S3 client to authenticate with RustFS.
#[derive(Clone, PartialEq, Eq)]
pub struct RustFSCredentials {
    access_key: String,
    secret_key: String,
}

impl fmt::Debug for RustFSCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RustFSCredentials")
            .field("access_key", &self.access_key)
            .field("secret_key", &"[REDACTED]")
            .finish()
    }
}

impl RustFSCredentials {
    /// Creates a credential pair for a throwaway RustFS test container.
    ///
    /// Avoid `/` in the access key. SigV4 uses `/` to separate the fields of the
    /// credential scope, so S3 clients may fail to sign requests with such a key.
    pub fn new(access_key: impl Into<String>, secret_key: impl Into<String>) -> Self {
        Self {
            access_key: access_key.into(),
            secret_key: secret_key.into(),
        }
    }

    /// Returns the S3 access key.
    pub fn access_key(&self) -> &str {
        &self.access_key
    }

    /// Returns the S3 secret key.
    pub fn secret_key(&self) -> &str {
        &self.secret_key
    }
}

impl Default for RustFSCredentials {
    fn default() -> Self {
        Self::new(DEFAULT_ACCESS_KEY, DEFAULT_SECRET_KEY)
    }
}

/// Module to work with [`RustFS`] inside of tests.
///
/// Starts an instance of RustFS based on the official [`RustFS docker image`].
/// The default pins version 1.0.7 and its multi-platform image digest, so upstream
/// tag changes do not change test behavior. Override the selection explicitly
/// with [`ImageExt::with_tag`](testcontainers::ImageExt::with_tag) when needed.
///
/// RustFS is a high-performance object storage server compatible with Amazon S3 APIs.
/// The container exposes port `9000` for API access and port `9001` for the web console by default.
///
/// [`RustFS::with_credentials`], [`RustFS::with_region`], [`RustFS::with_console_enabled`],
/// and [`RustFS::with_server_domains`] set the matching `RUSTFS_*` environment variables.
/// The defaults are region `us-east-1`, the console enabled, and no server domains.
/// Configure S3 clients for path-style addressing unless server domains are set.
///
/// `RUSTFS_ACCESS_KEY` and `RUSTFS_SECRET_KEY` are set only after
/// [`RustFS::with_credentials`]. Without it the image uses its built-in credentials,
/// access key `rustfsadmin` and secret key `rustfsadmin`, which
/// [`RustFS::credentials`] reports. Credentials can then come from another source,
/// such as `RUSTFS_ACCESS_KEY_FILE` and `RUSTFS_SECRET_KEY_FILE` set with
/// [`ImageExt::with_env_var`](testcontainers::ImageExt::with_env_var). The image
/// refuses to start when both a key and its `_FILE` variant are set.
///
/// # Example
/// ```
/// use testcontainers_modules::{rustfs::RustFS, testcontainers::runners::SyncRunner};
///
/// let rustfs_instance = RustFS::default()
///     .with_credentials("test-access-key", "test-secret-key")
///     .start()
///     .unwrap();
/// let host = rustfs_instance.get_host().unwrap();
/// let api_port = rustfs_instance.get_host_port_ipv4(9000).unwrap();
///
/// // Use the S3-compatible API at http://{host}:{api_port}
/// // with the credentials passed to `with_credentials` and path-style addressing.
/// ```
///
/// [`RustFS`]: https://rustfs.com/
/// [`RustFS docker image`]: https://hub.docker.com/r/rustfs/rustfs
#[derive(Debug, Clone)]
pub struct RustFS {
    credentials: RustFSCredentials,
    credentials_set: bool,
    region: String,
    console_enabled: bool,
    server_domains: Vec<String>,
}

impl Default for RustFS {
    fn default() -> Self {
        Self {
            credentials: RustFSCredentials::default(),
            credentials_set: false,
            region: DEFAULT_REGION.to_owned(),
            console_enabled: true,
            server_domains: Vec::new(),
        }
    }
}

impl RustFS {
    /// Sets the access key and secret key together for S3 authentication.
    ///
    /// This sets `RUSTFS_ACCESS_KEY` and `RUSTFS_SECRET_KEY`. Do not combine it
    /// with `RUSTFS_ACCESS_KEY_FILE` or `RUSTFS_SECRET_KEY_FILE`.
    /// See [`RustFSCredentials::new`] for key format notes.
    pub fn with_credentials(
        mut self,
        access_key: impl Into<String>,
        secret_key: impl Into<String>,
    ) -> Self {
        self.credentials = RustFSCredentials::new(access_key, secret_key);
        self.credentials_set = true;
        self
    }

    /// Returns the credentials passed to [`RustFS::with_credentials`], or the
    /// image's built-in `rustfsadmin` credentials when none were set.
    pub fn credentials(&self) -> &RustFSCredentials {
        &self.credentials
    }

    /// Sets the region reported to S3 clients. The default is `us-east-1`.
    pub fn with_region(mut self, region: impl Into<String>) -> Self {
        self.region = region.into();
        self
    }

    /// Returns the region configured for the image.
    pub fn region(&self) -> &str {
        &self.region
    }

    /// Enables or disables the web console. The console is enabled by default.
    ///
    /// Port `9001` stays published either way.
    pub fn with_console_enabled(mut self, enabled: bool) -> Self {
        self.console_enabled = enabled;
        self
    }

    /// Returns whether the web console is enabled.
    pub fn console_enabled(&self) -> bool {
        self.console_enabled
    }

    /// Sets domains used for virtual-hosted-style S3 requests.
    ///
    /// Clients must resolve bucket subdomains to the container host. Path-style
    /// requests work without this setting. The values are published as a
    /// comma-separated `RUSTFS_SERVER_DOMAINS` list. An empty iterator clears
    /// any domains set earlier.
    pub fn with_server_domains(
        mut self,
        domains: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.server_domains = domains.into_iter().map(Into::into).collect();
        self
    }

    /// Returns the configured S3 server domains.
    pub fn server_domains(&self) -> &[String] {
        &self.server_domains
    }
}

impl Image for RustFS {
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
            HttpWaitStrategy::new("/health/ready")
                .with_port(API_PORT)
                .with_response_matcher(|response| response.status().as_u16() == 200),
        )]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        let mut vars = vec![
            (
                Cow::Borrowed("RUSTFS_ADDRESS"),
                Cow::Owned(format!(":{}", API_PORT.as_u16())),
            ),
            (
                Cow::Borrowed("RUSTFS_REGION"),
                Cow::Borrowed(self.region.as_str()),
            ),
            (
                Cow::Borrowed("RUSTFS_CONSOLE_ENABLE"),
                Cow::Borrowed(if self.console_enabled {
                    "true"
                } else {
                    "false"
                }),
            ),
        ];
        if self.credentials_set {
            vars.push((
                Cow::Borrowed("RUSTFS_ACCESS_KEY"),
                Cow::Borrowed(self.credentials.access_key()),
            ));
            vars.push((
                Cow::Borrowed("RUSTFS_SECRET_KEY"),
                Cow::Borrowed(self.credentials.secret_key()),
            ));
        }
        if !self.server_domains.is_empty() {
            vars.push((
                Cow::Borrowed("RUSTFS_SERVER_DOMAINS"),
                Cow::Owned(self.server_domains.join(",")),
            ));
        }
        vars
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        ["/data"]
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[API_PORT, CONSOLE_PORT]
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use aws_config::BehaviorVersion;
    use aws_sdk_s3::{
        config::{Credentials, Region},
        presigning::PresigningConfig,
        primitives::ByteStream,
        Client,
    };
    use testcontainers::{runners::AsyncRunner, ImageExt};

    use super::*;

    fn env_map(rustfs: &RustFS) -> HashMap<String, String> {
        rustfs
            .env_vars()
            .into_iter()
            .map(|(key, value)| (key.into().into_owned(), value.into().into_owned()))
            .collect()
    }

    #[test]
    fn keeps_published_image_ports_and_readiness() {
        let rustfs = RustFS::default();
        assert_eq!(rustfs.name(), NAME);
        assert_eq!(
            rustfs.image_selection(),
            ImageSelection::TagAndDigest {
                tag: TAG.into(),
                digest: DIGEST.into(),
            }
        );
        assert_eq!(rustfs.expose_ports(), &[API_PORT, CONSOLE_PORT]);
        assert_eq!(rustfs.cmd().into_iter().count(), 1);
        assert_eq!(rustfs.ready_conditions().len(), 1);
    }

    #[test]
    fn typed_configuration_sets_environment() {
        let default_rustfs = RustFS::default();
        let defaults = env_map(&default_rustfs);
        assert_eq!(defaults.len(), 3);
        assert_eq!(defaults["RUSTFS_ADDRESS"], ":9000");
        assert!(!defaults.contains_key("RUSTFS_ACCESS_KEY"));
        assert!(!defaults.contains_key("RUSTFS_SECRET_KEY"));
        assert_eq!(
            default_rustfs.credentials().access_key(),
            DEFAULT_ACCESS_KEY
        );
        assert_eq!(
            default_rustfs.credentials().secret_key(),
            DEFAULT_SECRET_KEY
        );
        assert_eq!(defaults["RUSTFS_REGION"], DEFAULT_REGION);
        assert_eq!(defaults["RUSTFS_CONSOLE_ENABLE"], "true");
        assert!(!defaults.contains_key("RUSTFS_SERVER_DOMAINS"));
        assert!(!defaults.contains_key("RUSTFS_CONSOLE_ADDRESS"));

        let rustfs = RustFS::default()
            .with_credentials("access-key", "secret-key")
            .with_region("eu-west-1")
            .with_console_enabled(false)
            .with_server_domains(["s3.example.com", "s3.example.org"]);
        let env = env_map(&rustfs);
        assert_eq!(env["RUSTFS_ACCESS_KEY"], "access-key");
        assert_eq!(env["RUSTFS_SECRET_KEY"], "secret-key");
        assert_eq!(env["RUSTFS_REGION"], "eu-west-1");
        assert_eq!(env["RUSTFS_CONSOLE_ENABLE"], "false");
        assert_eq!(
            env["RUSTFS_SERVER_DOMAINS"],
            "s3.example.com,s3.example.org"
        );
        assert_eq!(rustfs.credentials().access_key(), "access-key");
        assert_eq!(rustfs.credentials().secret_key(), "secret-key");
        assert_eq!(rustfs.region(), "eu-west-1");
        assert!(!rustfs.console_enabled());
        assert_eq!(
            rustfs.server_domains(),
            ["s3.example.com".to_owned(), "s3.example.org".to_owned()]
        );
        assert!(!format!("{rustfs:?}").contains("secret-key"));

        let cleared = rustfs.with_server_domains(std::iter::empty::<String>());
        assert!(cleared.server_domains().is_empty());
        assert!(!env_map(&cleared).contains_key("RUSTFS_SERVER_DOMAINS"));
    }

    #[tokio::test]
    async fn rustfs_buckets() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let rustfs = RustFS::default().with_credentials("test-access-key", "test-secret-key");
        let node = rustfs.start().await?;
        let endpoint = format!("http://{}", node.get_endpoint(API_PORT).await?);
        let client = build_s3_client(
            &endpoint,
            node.image().credentials().access_key(),
            node.image().credentials().secret_key(),
            node.image().region(),
        )
        .await;

        let bucket_name = "test-bucket";

        client
            .create_bucket()
            .bucket(bucket_name)
            .send()
            .await
            .expect("Failed to create test bucket");

        let buckets = client
            .list_buckets()
            .send()
            .await
            .expect("Failed to get list of buckets")
            .buckets
            .unwrap();

        let bucket_exists = buckets
            .iter()
            .any(|bucket| bucket.name.as_deref() == Some(bucket_name));
        assert!(bucket_exists, "Bucket {bucket_name} not found");

        client
            .put_object()
            .bucket(bucket_name)
            .key("hello.txt")
            .body(ByteStream::from_static(b"Hello RustFS"))
            .send()
            .await?;
        let object = client
            .get_object()
            .bucket(bucket_name)
            .key("hello.txt")
            .send()
            .await?;
        assert_eq!(object.body.collect().await?.into_bytes(), "Hello RustFS");
        Ok(())
    }

    #[tokio::test]
    async fn rustfs_default_credentials() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default().start().await?;
        let endpoint = format!("http://{}", node.get_endpoint(API_PORT).await?);
        let client = build_s3_client(
            &endpoint,
            node.image().credentials().access_key(),
            node.image().credentials().secret_key(),
            node.image().region(),
        )
        .await;
        client.list_buckets().send().await?;
        Ok(())
    }

    #[tokio::test]
    async fn rustfs_file_credentials() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_copy_to(
                "/run/secrets/rustfs_access_key",
                b"file-access-key".to_vec(),
            )
            .with_copy_to(
                "/run/secrets/rustfs_secret_key",
                b"file-secret-key".to_vec(),
            )
            .with_env_var("RUSTFS_ACCESS_KEY_FILE", "/run/secrets/rustfs_access_key")
            .with_env_var("RUSTFS_SECRET_KEY_FILE", "/run/secrets/rustfs_secret_key")
            .start()
            .await?;
        let endpoint = format!("http://{}", node.get_endpoint(API_PORT).await?);
        let client = build_s3_client(
            &endpoint,
            "file-access-key",
            "file-secret-key",
            node.image().region(),
        )
        .await;
        client.list_buckets().send().await?;
        Ok(())
    }

    #[tokio::test]
    async fn rustfs_without_console() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let rustfs = RustFS::default()
            .with_credentials("console-off-access", "console-off-secret")
            .with_region("eu-west-1")
            .with_console_enabled(false);
        let node = rustfs.start().await?;
        assert!(!node.image().console_enabled());
        assert_eq!(node.image().region(), "eu-west-1");

        let endpoint = format!("http://{}", node.get_endpoint(API_PORT).await?);
        let client = build_s3_client(
            &endpoint,
            node.image().credentials().access_key(),
            node.image().credentials().secret_key(),
            node.image().region(),
        )
        .await;
        client.list_buckets().send().await?;
        Ok(())
    }

    #[tokio::test]
    async fn rustfs_virtual_hosted_style_with_server_domains(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let domain = "s3.rustfs.test";
        let bucket_name = "virtual-host-bucket";
        let rustfs = RustFS::default()
            .with_credentials("vhost-access-key", "vhost-secret-key")
            .with_server_domains([domain]);
        let node = rustfs.start().await?;

        let api_endpoint = node.get_endpoint(API_PORT).await?;
        let path_style_client = build_s3_client(
            &format!("http://{api_endpoint}"),
            node.image().credentials().access_key(),
            node.image().credentials().secret_key(),
            node.image().region(),
        )
        .await;
        path_style_client
            .create_bucket()
            .bucket(bucket_name)
            .send()
            .await?;
        path_style_client
            .put_object()
            .bucket(bucket_name)
            .key("hello.txt")
            .body(ByteStream::from_static(b"Hello virtual host"))
            .send()
            .await?;

        let virtual_host_client = build_s3_client_with(
            &format!("http://{domain}:{}", api_endpoint.port()),
            node.image().credentials().access_key(),
            node.image().credentials().secret_key(),
            node.image().region(),
            false,
        )
        .await;
        let request = virtual_host_client
            .get_object()
            .bucket(bucket_name)
            .key("hello.txt")
            .presigned(PresigningConfig::expires_in(Duration::from_secs(300))?)
            .await?;
        let bucket_host = format!("{bucket_name}.{domain}");
        assert!(
            request.uri().starts_with(&format!(
                "http://{bucket_host}:{}/hello.txt?",
                api_endpoint.port()
            )),
            "unexpected presigned URL {}",
            request.uri()
        );

        let http = reqwest::Client::builder()
            .no_proxy()
            .resolve(&bucket_host, api_endpoint)
            .build()?;
        let response = http.get(request.uri()).send().await?;
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(response.text().await?, "Hello virtual host");
        Ok(())
    }

    async fn build_s3_client(
        endpoint: &str,
        access_key: &str,
        secret_key: &str,
        region: &str,
    ) -> Client {
        build_s3_client_with(endpoint, access_key, secret_key, region, true).await
    }

    async fn build_s3_client_with(
        endpoint: &str,
        access_key: &str,
        secret_key: &str,
        region: &str,
        force_path_style: bool,
    ) -> Client {
        let creds = Credentials::new(access_key, secret_key, None, None, "test");
        let shared_config = aws_config::defaults(BehaviorVersion::latest())
            .region(Region::new(region.to_owned()))
            .endpoint_url(endpoint)
            .credentials_provider(creds)
            .load()
            .await;
        let s3_config = aws_sdk_s3::config::Builder::from(&shared_config)
            .force_path_style(force_path_style)
            .build();
        Client::from_conf(s3_config)
    }
}
