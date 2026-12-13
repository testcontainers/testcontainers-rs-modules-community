use std::{borrow::Cow, collections::HashMap, error::Error, fmt, net::SocketAddr};

#[cfg(feature = "blocking")]
use testcontainers::Container;
use testcontainers::{
    core::{
        wait::HttpWaitStrategy, ContainerPort, EndpointError, ExecCommand, ImageSelection, WaitFor,
    },
    ContainerAsync, Image, TestcontainersError,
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

/// Connection settings read from a running RustFS container.
///
/// The values come from the running server's environment and command line, so they
/// include overrides set with
/// [`ImageExt::with_env_var`](testcontainers::ImageExt::with_env_var) and
/// [`ImageExt::with_cmd`](testcontainers::ImageExt::with_cmd) as well as the typed
/// [`RustFS`] settings. A server flag wins over its environment variable, as it does
/// in RustFS: `--address`, `--console-address`, `--console-enable`, `--region`,
/// `--access-key`, `--access-key-file`, `--secret-key`, and `--secret-key-file`.
///
/// - The API and console ports come from `RUSTFS_ADDRESS` and `RUSTFS_CONSOLE_ADDRESS`.
/// - Each key comes from `RUSTFS_ACCESS_KEY` or `RUSTFS_SECRET_KEY`, or the file named
///   by its `_FILE` variant. `MINIO_ACCESS_KEY`, `MINIO_SECRET_KEY`, and their `_FILE`
///   forms supply that value when the `RUSTFS_` name is unset, which is the copy
///   RustFS 1.0.7 makes before it reads credentials. An explicit `RUSTFS_` value stays
///   ahead of the `MINIO_` one. The fallbacks are `RUSTFS_ROOT_USER`/`RUSTFS_ROOT_PASSWORD`,
///   then `MINIO_ROOT_USER`/`MINIO_ROOT_PASSWORD`, then the built-in `rustfsadmin`.
/// - The region comes from `RUSTFS_REGION`.
/// - The console is reported when it is enabled, its address is not blank, and its
///   port is published. RustFS enables the console unless `RUSTFS_CONSOLE_ENABLE` is
///   `false`. A blank address means the console is not listening. A container that
///   publishes only the S3 port has no console endpoint.
///
/// The environment, the server command line, and any credential files are read by
/// running `cat` in the container.
///
/// Endpoints use [`ContainerAsync::get_endpoint`], so they hold a concrete IPv4 or
/// IPv6 address. They always use `http`; TLS configured with `RUSTFS_TLS_PATH` is
/// not detected. Configure S3 clients for path-style addressing unless server
/// domains are set.
///
/// # Example
/// ```
/// use testcontainers_modules::{
///     rustfs::{RustFS, RustFSConnectionInfo},
///     testcontainers::runners::AsyncRunner,
/// };
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let rustfs_instance = RustFS::default()
///     .with_credentials("test-access-key", "test-secret-key")
///     .start()
///     .await?;
/// let connection = RustFSConnectionInfo::from_async_container(&rustfs_instance).await?;
/// assert_eq!(connection.credentials().access_key(), "test-access-key");
///
/// // Configure an S3 client with connection.s3_endpoint(), connection.credentials(),
/// // connection.region(), and path-style addressing.
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustFSConnectionInfo {
    s3_endpoint: String,
    console_endpoint: Option<String>,
    credentials: RustFSCredentials,
    region: String,
}

impl RustFSConnectionInfo {
    /// Reads connection settings from an asynchronously started RustFS container.
    pub async fn from_async_container(
        container: &ContainerAsync<RustFS>,
    ) -> Result<Self, RustFSConnectionError> {
        let environ = exec_stdout_async(container, ["cat", "/proc/1/environ"]).await?;
        let cmdline = exec_stdout_async(container, ["cat", "/proc/1/cmdline"]).await?;
        let settings = Settings::resolve(&parse_environ(&environ), &parse_cmdline(&cmdline))?;

        let access_key = match settings.access_key.file() {
            Some((variable, path)) => {
                let contents = exec_stdout_async(container, ["cat", path]).await?;
                read_key_file(variable, path, &contents)?
            }
            None => settings.access_key.value_or(DEFAULT_ACCESS_KEY),
        };
        let secret_key = match settings.secret_key.file() {
            Some((variable, path)) => {
                let contents = exec_stdout_async(container, ["cat", path]).await?;
                read_key_file(variable, path, &contents)?
            }
            None => settings.secret_key.value_or(DEFAULT_SECRET_KEY),
        };

        let s3_endpoint = container.get_endpoint(settings.api_port).await?;
        let console_endpoint = match settings.console_port {
            Some(port) => published(container.get_endpoint(port).await)?,
            None => None,
        };

        Ok(Self::new(
            s3_endpoint,
            console_endpoint,
            access_key,
            secret_key,
            settings.region,
        ))
    }

    /// Reads connection settings from a synchronously started RustFS container.
    #[cfg(feature = "blocking")]
    pub fn from_container(container: &Container<RustFS>) -> Result<Self, RustFSConnectionError> {
        let environ = exec_stdout_sync(container, ["cat", "/proc/1/environ"])?;
        let cmdline = exec_stdout_sync(container, ["cat", "/proc/1/cmdline"])?;
        let settings = Settings::resolve(&parse_environ(&environ), &parse_cmdline(&cmdline))?;

        let access_key = match settings.access_key.file() {
            Some((variable, path)) => {
                let contents = exec_stdout_sync(container, ["cat", path])?;
                read_key_file(variable, path, &contents)?
            }
            None => settings.access_key.value_or(DEFAULT_ACCESS_KEY),
        };
        let secret_key = match settings.secret_key.file() {
            Some((variable, path)) => {
                let contents = exec_stdout_sync(container, ["cat", path])?;
                read_key_file(variable, path, &contents)?
            }
            None => settings.secret_key.value_or(DEFAULT_SECRET_KEY),
        };

        let s3_endpoint = container.get_endpoint(settings.api_port)?;
        let console_endpoint = match settings.console_port {
            Some(port) => published(container.get_endpoint(port))?,
            None => None,
        };

        Ok(Self::new(
            s3_endpoint,
            console_endpoint,
            access_key,
            secret_key,
            settings.region,
        ))
    }

    fn new(
        s3_endpoint: SocketAddr,
        console_endpoint: Option<SocketAddr>,
        access_key: String,
        secret_key: String,
        region: String,
    ) -> Self {
        Self {
            s3_endpoint: http_url(s3_endpoint),
            console_endpoint: console_endpoint.map(http_url),
            credentials: RustFSCredentials::new(access_key, secret_key),
            region,
        }
    }

    /// Returns the S3 API endpoint, for example `http://127.0.0.1:32768`.
    pub fn s3_endpoint(&self) -> &str {
        &self.s3_endpoint
    }

    /// Returns the web console endpoint, or `None` when the console is disabled
    /// or its port is not published.
    pub fn console_endpoint(&self) -> Option<&str> {
        self.console_endpoint.as_deref()
    }

    /// Returns the credentials the server accepts.
    pub fn credentials(&self) -> &RustFSCredentials {
        &self.credentials
    }

    /// Returns the region the server reports.
    pub fn region(&self) -> &str {
        &self.region
    }
}

/// An error returned when connection settings cannot be read from a RustFS container.
#[derive(Debug)]
#[non_exhaustive]
pub enum RustFSConnectionError {
    /// The container could not be inspected or a command could not be run in it.
    Container(TestcontainersError),
    /// A published endpoint could not be determined.
    Endpoint(EndpointError),
    /// A command run in the container to read its settings failed.
    Exec {
        /// The command that failed.
        command: String,
        /// The command's exit code.
        exit_code: i64,
        /// The command's standard error output.
        stderr: String,
    },
    /// An environment variable holds a value RustFS cannot use.
    InvalidSetting {
        /// The environment variable.
        variable: &'static str,
        /// Why the value cannot be used.
        reason: String,
    },
    /// The server command sets a region this helper cannot report.
    UnsupportedConfiguration {
        /// Why the command cannot be turned into a region.
        reason: String,
    },
}

impl fmt::Display for RustFSConnectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Container(error) => write!(formatter, "failed to inspect container: {error}"),
            Self::Endpoint(error) => write!(formatter, "failed to resolve endpoint: {error}"),
            Self::Exec {
                command,
                exit_code,
                stderr,
            } => write!(
                formatter,
                "`{command}` exited with code {exit_code}: {}",
                stderr.trim()
            ),
            Self::InvalidSetting { variable, reason } => {
                write!(formatter, "invalid {variable}: {reason}")
            }
            Self::UnsupportedConfiguration { reason } => {
                write!(formatter, "unsupported configuration: {reason}")
            }
        }
    }
}

impl Error for RustFSConnectionError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Container(error) => Some(error),
            Self::Endpoint(error) => Some(error),
            Self::Exec { .. }
            | Self::InvalidSetting { .. }
            | Self::UnsupportedConfiguration { .. } => None,
        }
    }
}

impl From<TestcontainersError> for RustFSConnectionError {
    fn from(error: TestcontainersError) -> Self {
        Self::Container(error)
    }
}

impl From<EndpointError> for RustFSConnectionError {
    fn from(error: EndpointError) -> Self {
        Self::Endpoint(error)
    }
}

/// Where the server reads one of its root credentials from.
#[derive(Debug, PartialEq, Eq)]
enum KeySource {
    Value(String),
    File {
        variable: &'static str,
        path: String,
    },
    Default,
}

impl KeySource {
    /// Resolves the source the way RustFS does. A `_FILE` path has to be read separately.
    fn from_env(
        env: &HashMap<String, String>,
        variable: &'static str,
        file_variable: &'static str,
        aliases: [&'static str; 2],
    ) -> Result<Self, RustFSConnectionError> {
        if let Some(value) = env.get(variable) {
            return non_empty(variable, value).map(Self::Value);
        }
        if let Some(path) = env.get(file_variable) {
            return Ok(Self::File {
                variable: file_variable,
                path: path.clone(),
            });
        }
        for alias in aliases {
            if let Some(value) = env.get(alias) {
                return non_empty(alias, value).map(Self::Value);
            }
        }
        Ok(Self::Default)
    }

    /// Returns the variable and path to read when the key comes from a file.
    fn file(&self) -> Option<(&'static str, &str)> {
        match self {
            Self::File { variable, path } => Some((variable, path.as_str())),
            Self::Value(_) | Self::Default => None,
        }
    }

    /// Returns the key for a source that is not a file.
    fn value_or(&self, default: &str) -> String {
        match self {
            Self::Value(value) => value.clone(),
            Self::File { .. } | Self::Default => default.to_owned(),
        }
    }
}

/// Settings resolved from the server's environment and command line.
#[derive(Debug, PartialEq, Eq)]
struct Settings {
    api_port: ContainerPort,
    console_port: Option<ContainerPort>,
    access_key: KeySource,
    secret_key: KeySource,
    region: String,
}

impl Settings {
    /// Resolves settings in RustFS order: `MINIO_` credential names are copied onto
    /// unset `RUSTFS_` names, then server flags replace their variables.
    fn resolve(
        env: &HashMap<String, String>,
        args: &[String],
    ) -> Result<Self, RustFSConnectionError> {
        let mut env = apply_external_credential_mapping(env);
        apply_command_line(&mut env, args)?;
        Self::from_effective_env(&env)
    }

    fn from_effective_env(env: &HashMap<String, String>) -> Result<Self, RustFSConnectionError> {
        let api_port = address_port(env, "RUSTFS_ADDRESS", API_PORT)?;
        // RustFS accepts only `true` or `false` here and enables the console when unset.
        let console_enabled = env
            .get("RUSTFS_CONSOLE_ENABLE")
            .is_none_or(|value| value != "false");
        let console_port = if console_enabled {
            match env.get("RUSTFS_CONSOLE_ADDRESS") {
                Some(address) if address.trim().is_empty() => None,
                _ => Some(address_port(env, "RUSTFS_CONSOLE_ADDRESS", CONSOLE_PORT)?),
            }
        } else {
            None
        };
        Ok(Self {
            api_port,
            console_port,
            access_key: KeySource::from_env(
                env,
                "RUSTFS_ACCESS_KEY",
                "RUSTFS_ACCESS_KEY_FILE",
                ["RUSTFS_ROOT_USER", "MINIO_ROOT_USER"],
            )?,
            secret_key: KeySource::from_env(
                env,
                "RUSTFS_SECRET_KEY",
                "RUSTFS_SECRET_KEY_FILE",
                ["RUSTFS_ROOT_PASSWORD", "MINIO_ROOT_PASSWORD"],
            )?,
            region: env
                .get("RUSTFS_REGION")
                .map(|region| region.trim())
                .filter(|region| !region.is_empty())
                .unwrap_or(DEFAULT_REGION)
                .to_owned(),
        })
    }
}

/// Copies `MINIO_ACCESS_KEY`, `MINIO_SECRET_KEY`, and their `_FILE` forms onto the
/// `RUSTFS_` names when those names are unset.
///
/// RustFS 1.0.7 does this in the server process, so `/proc/1/environ` still has
/// the original `MINIO_` names. An existing `RUSTFS_` value is left in place.
fn apply_external_credential_mapping(env: &HashMap<String, String>) -> HashMap<String, String> {
    let mut mapped = env.clone();
    for suffix in [
        "ACCESS_KEY",
        "ACCESS_KEY_FILE",
        "SECRET_KEY",
        "SECRET_KEY_FILE",
    ] {
        let canonical = format!("RUSTFS_{suffix}");
        if mapped.contains_key(&canonical) {
            continue;
        }
        let source = format!("MINIO_{suffix}");
        if let Some(value) = mapped.get(&source).cloned() {
            mapped.insert(canonical, value);
        }
    }
    mapped
}

/// Server flags and the environment variables they replace.
///
/// RustFS 1.0.7 declares each flag with `env = "<variable>"`, so the flag wins.
const VALUE_FLAGS: [(&str, &str); 7] = [
    ("--address", "RUSTFS_ADDRESS"),
    ("--console-address", "RUSTFS_CONSOLE_ADDRESS"),
    ("--region", "RUSTFS_REGION"),
    ("--access-key", "RUSTFS_ACCESS_KEY"),
    ("--access-key-file", "RUSTFS_ACCESS_KEY_FILE"),
    ("--secret-key", "RUSTFS_SECRET_KEY"),
    ("--secret-key-file", "RUSTFS_SECRET_KEY_FILE"),
];

/// Applies server flags from the command line to the environment.
///
/// `args` is the full command line, starting with the program. Flags take
/// `--flag value` or `--flag=value`, `--console-enable` takes no value, and
/// parsing stops at `--`. A key flag also clears the other form of that key, so
/// `--access-key` replaces `RUSTFS_ACCESS_KEY_FILE` as well as `RUSTFS_ACCESS_KEY`.
fn apply_command_line(
    env: &mut HashMap<String, String>,
    args: &[String],
) -> Result<(), RustFSConnectionError> {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--" {
            break;
        }
        if arg == "--console-enable" {
            env.insert("RUSTFS_CONSOLE_ENABLE".to_owned(), "true".to_owned());
            continue;
        }
        let (name, inline_value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg.as_str(), None),
        };
        let Some(&(flag, variable)) = VALUE_FLAGS.iter().find(|(flag, _)| *flag == name) else {
            continue;
        };
        let value = match inline_value {
            Some(value) => value.to_owned(),
            None => match args.next() {
                Some(value) if value != "--" => value.clone(),
                _ => {
                    return Err(RustFSConnectionError::UnsupportedConfiguration {
                        reason: format!("`{flag}` has no value"),
                    })
                }
            },
        };
        if let Some(key_variable) = variable.strip_suffix("_FILE") {
            env.remove(key_variable);
        } else if variable.ends_with("_KEY") {
            env.remove(&format!("{variable}_FILE"));
        }
        env.insert(variable.to_owned(), value);
    }
    Ok(())
}

/// Reads the container port from an `[host]:port` listener address.
fn address_port(
    env: &HashMap<String, String>,
    variable: &'static str,
    default: ContainerPort,
) -> Result<ContainerPort, RustFSConnectionError> {
    let Some(address) = env.get(variable) else {
        return Ok(default);
    };
    address
        .trim()
        .rsplit_once(':')
        .and_then(|(_, port)| port.parse::<u16>().ok())
        .map(ContainerPort::Tcp)
        .ok_or_else(|| RustFSConnectionError::InvalidSetting {
            variable,
            reason: format!("expected `[host]:port`, found `{address}`"),
        })
}

fn non_empty(variable: &'static str, value: &str) -> Result<String, RustFSConnectionError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(RustFSConnectionError::InvalidSetting {
            variable,
            reason: "the value is empty".to_owned(),
        });
    }
    Ok(value.to_owned())
}

fn read_key_file(
    variable: &'static str,
    path: &str,
    contents: &[u8],
) -> Result<String, RustFSConnectionError> {
    let contents =
        std::str::from_utf8(contents).map_err(|_| RustFSConnectionError::InvalidSetting {
            variable,
            reason: format!("`{path}` is not valid UTF-8"),
        })?;
    non_empty(variable, contents)
}

/// Splits `/proc/<pid>/cmdline`. Each argument ends with a NUL byte, and empty
/// arguments are kept because a flag can take an empty value.
fn parse_cmdline(cmdline: &[u8]) -> Vec<String> {
    let cmdline = cmdline.strip_suffix(&[0]).unwrap_or(cmdline);
    if cmdline.is_empty() {
        return Vec::new();
    }
    cmdline
        .split(|byte| *byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

fn parse_environ(environ: &[u8]) -> HashMap<String, String> {
    environ
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (name, value) = entry.split_once('=')?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// Treats an unpublished port as absent and passes other errors through.
fn published(
    endpoint: Result<SocketAddr, EndpointError>,
) -> Result<Option<SocketAddr>, RustFSConnectionError> {
    match endpoint {
        Ok(address) => Ok(Some(address)),
        Err(EndpointError::PortNotPublished { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn http_url(address: SocketAddr) -> String {
    format!("http://{address}")
}

async fn exec_stdout_async<const N: usize>(
    container: &ContainerAsync<RustFS>,
    command: [&str; N],
) -> Result<Vec<u8>, RustFSConnectionError> {
    let mut result = container.exec(ExecCommand::new(command)).await?;
    let stdout = result.stdout_to_vec().await?;
    let stderr = result.stderr_to_vec().await?;
    check_exit(&command, result.exit_code().await?, stderr)?;
    Ok(stdout)
}

#[cfg(feature = "blocking")]
fn exec_stdout_sync<const N: usize>(
    container: &Container<RustFS>,
    command: [&str; N],
) -> Result<Vec<u8>, RustFSConnectionError> {
    let mut result = container.exec(ExecCommand::new(command))?;
    let stdout = result.stdout_to_vec()?;
    let stderr = result.stderr_to_vec()?;
    check_exit(&command, result.exit_code()?, stderr)?;
    Ok(stdout)
}

fn check_exit(
    command: &[&str],
    exit_code: Option<i64>,
    stderr: Vec<u8>,
) -> Result<(), RustFSConnectionError> {
    match exit_code {
        Some(0) | None => Ok(()),
        Some(exit_code) => Err(RustFSConnectionError::Exec {
            command: command.join(" "),
            exit_code,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }),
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

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// Resolves settings for a server started without flags.
    fn from_env(env: &HashMap<String, String>) -> Result<Settings, RustFSConnectionError> {
        Settings::resolve(env, &[])
    }

    fn args(args: &[&str]) -> Vec<String> {
        std::iter::once("/usr/bin/rustfs")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn settings_default_to_the_typed_configuration() -> Result<(), RustFSConnectionError> {
        let settings = from_env(&env_map(&RustFS::default()))?;
        assert_eq!(
            settings,
            Settings {
                api_port: API_PORT,
                console_port: Some(CONSOLE_PORT),
                access_key: KeySource::Default,
                secret_key: KeySource::Default,
                region: DEFAULT_REGION.to_owned(),
            }
        );

        let typed = RustFS::default()
            .with_credentials("typed-access", "typed-secret")
            .with_region("eu-west-1")
            .with_console_enabled(false);
        let settings = from_env(&env_map(&typed))?;
        assert_eq!(settings.console_port, None);
        assert_eq!(
            settings.access_key,
            KeySource::Value("typed-access".to_owned())
        );
        assert_eq!(
            settings.secret_key,
            KeySource::Value("typed-secret".to_owned())
        );
        assert_eq!(settings.region, "eu-west-1");
        Ok(())
    }

    #[test]
    fn settings_follow_environment_overrides() -> Result<(), RustFSConnectionError> {
        let settings = from_env(&env(&[
            ("RUSTFS_ADDRESS", "[::]:9100"),
            ("RUSTFS_CONSOLE_ADDRESS", "0.0.0.0:9101"),
            ("RUSTFS_CONSOLE_ENABLE", "true"),
            ("RUSTFS_ACCESS_KEY_FILE", "/run/secrets/access"),
            ("RUSTFS_ROOT_USER", "root-user"),
            ("RUSTFS_ROOT_PASSWORD", "root-password"),
            ("MINIO_ROOT_PASSWORD", "minio-password"),
            ("RUSTFS_REGION", "ap-south-1"),
        ]))?;
        assert_eq!(settings.api_port, ContainerPort::Tcp(9100));
        assert_eq!(settings.console_port, Some(ContainerPort::Tcp(9101)));
        assert_eq!(
            settings.access_key,
            KeySource::File {
                variable: "RUSTFS_ACCESS_KEY_FILE",
                path: "/run/secrets/access".to_owned(),
            }
        );
        assert_eq!(
            settings.secret_key,
            KeySource::Value("root-password".to_owned())
        );
        assert_eq!(settings.region, "ap-south-1");

        let settings = from_env(&env(&[
            ("RUSTFS_ACCESS_KEY", " direct-key "),
            ("RUSTFS_ROOT_USER", "root-user"),
            ("MINIO_ROOT_PASSWORD", "minio-password"),
            ("RUSTFS_CONSOLE_ENABLE", "false"),
        ]))?;
        assert_eq!(settings.api_port, API_PORT);
        assert_eq!(settings.console_port, None);
        assert_eq!(
            settings.access_key,
            KeySource::Value("direct-key".to_owned())
        );
        assert_eq!(
            settings.secret_key,
            KeySource::Value("minio-password".to_owned())
        );
        assert_eq!(settings.region, DEFAULT_REGION);

        let settings = from_env(&env(&[
            ("MINIO_ACCESS_KEY", "minio-access"),
            ("MINIO_SECRET_KEY_FILE", "/run/secrets/minio_secret"),
            ("RUSTFS_ROOT_USER", "root-user"),
            ("RUSTFS_ROOT_PASSWORD", "root-password"),
            ("RUSTFS_CONSOLE_ENABLE", "true"),
            ("RUSTFS_CONSOLE_ADDRESS", " "),
        ]))?;
        assert_eq!(
            settings.access_key,
            KeySource::Value("minio-access".to_owned())
        );
        assert_eq!(
            settings.secret_key,
            KeySource::File {
                variable: "RUSTFS_SECRET_KEY_FILE",
                path: "/run/secrets/minio_secret".to_owned(),
            }
        );
        assert_eq!(settings.console_port, None);
        assert_eq!(settings.api_port, API_PORT);

        let settings = from_env(&env(&[
            ("RUSTFS_ACCESS_KEY", "canonical-access"),
            ("MINIO_ACCESS_KEY", "mapped-access"),
            ("MINIO_SECRET_KEY", "mapped-secret"),
        ]))?;
        assert_eq!(
            settings.access_key,
            KeySource::Value("canonical-access".to_owned())
        );
        assert_eq!(
            settings.secret_key,
            KeySource::Value("mapped-secret".to_owned())
        );
        Ok(())
    }

    #[test]
    fn settings_reject_unusable_values() {
        for (variable, value) in [
            ("RUSTFS_ADDRESS", "9000"),
            ("RUSTFS_ADDRESS", ":api"),
            ("RUSTFS_ACCESS_KEY", "  "),
            ("MINIO_ROOT_PASSWORD", ""),
        ] {
            let error = from_env(&env(&[(variable, value)])).unwrap_err();
            assert!(
                matches!(
                    error,
                    RustFSConnectionError::InvalidSetting { variable: reported, .. }
                        if reported == variable
                ),
                "{variable}={value:?} gave {error}"
            );
        }
        // The console address is only read when the console is enabled.
        assert!(from_env(&env(&[
            ("RUSTFS_CONSOLE_ENABLE", "false"),
            ("RUSTFS_CONSOLE_ADDRESS", "bad"),
        ]))
        .is_ok());
    }

    #[test]
    fn console_is_enabled_unless_disabled() -> Result<(), RustFSConnectionError> {
        // RustFS 1.0.7 starts the console when RUSTFS_CONSOLE_ENABLE is unset.
        assert_eq!(from_env(&env(&[]))?.console_port, Some(CONSOLE_PORT));
        assert_eq!(
            from_env(&env(&[("RUSTFS_CONSOLE_ENABLE", "true")]))?.console_port,
            Some(CONSOLE_PORT)
        );
        assert_eq!(
            from_env(&env(&[("RUSTFS_CONSOLE_ENABLE", "false")]))?.console_port,
            None
        );
        assert_eq!(
            from_env(&env(&[("RUSTFS_CONSOLE_ADDRESS", " ")]))?.console_port,
            None
        );
        Ok(())
    }

    #[test]
    fn server_flags_override_the_environment() -> Result<(), RustFSConnectionError> {
        let typed = env_map(
            &RustFS::default()
                .with_credentials("typed-access", "typed-secret")
                .with_region("us-east-1")
                .with_console_enabled(false),
        );
        let settings = Settings::resolve(
            &typed,
            &args(&[
                "server",
                "--access-key",
                "cli-access",
                "--secret-key=cli-secret",
                "--region",
                "eu-west-1",
                "--console-enable",
                "--console-address=:9101",
                "--address",
                "[::]:9100",
                "/data",
            ]),
        )?;
        assert_eq!(
            settings,
            Settings {
                api_port: ContainerPort::Tcp(9100),
                console_port: Some(ContainerPort::Tcp(9101)),
                access_key: KeySource::Value("cli-access".to_owned()),
                secret_key: KeySource::Value("cli-secret".to_owned()),
                region: "eu-west-1".to_owned(),
            }
        );

        // A key flag replaces both environment forms of that key, including
        // MINIO_ names copied onto RUSTFS_ names.
        let settings = Settings::resolve(
            &env(&[
                ("RUSTFS_ACCESS_KEY", "env-access"),
                ("MINIO_SECRET_KEY", "minio-secret"),
            ]),
            &args(&[
                "--access-key-file",
                "/run/secrets/access",
                "--secret-key-file=/run/secrets/secret",
            ]),
        )?;
        assert_eq!(
            settings.access_key,
            KeySource::File {
                variable: "RUSTFS_ACCESS_KEY_FILE",
                path: "/run/secrets/access".to_owned(),
            }
        );
        assert_eq!(
            settings.secret_key,
            KeySource::File {
                variable: "RUSTFS_SECRET_KEY_FILE",
                path: "/run/secrets/secret".to_owned(),
            }
        );

        // A blank console address from the command line disables the console.
        let settings = Settings::resolve(
            &typed,
            &args(&["--console-enable", "--console-address", " "]),
        )?;
        assert_eq!(settings.console_port, None);
        let settings =
            Settings::resolve(&typed, &args(&["--console-enable", "--console-address="]))?;
        assert_eq!(settings.console_port, None);

        // Arguments after `--` are not flags, and unrelated flags are skipped.
        let settings = Settings::resolve(
            &typed,
            &args(&[
                "--server-domains",
                "s3.test",
                "/data",
                "--",
                "--region",
                "ap-south-1",
            ]),
        )?;
        assert_eq!(settings.region, "us-east-1");
        assert_eq!(
            settings.access_key,
            KeySource::Value("typed-access".to_owned())
        );
        Ok(())
    }

    #[test]
    fn server_flags_without_values_are_reported() {
        for flags in [
            &["--region"][..],
            &["--access-key", "--"],
            &["/data", "--console-address"],
        ] {
            let error = Settings::resolve(&env(&[]), &args(flags)).unwrap_err();
            assert!(
                matches!(
                    error,
                    RustFSConnectionError::UnsupportedConfiguration { .. }
                ),
                "{flags:?} gave {error}"
            );
        }
    }

    #[test]
    fn helpers_parse_container_output() {
        assert_eq!(
            parse_environ(b"RUSTFS_ADDRESS=:9000\0RUSTFS_SERVER_DOMAINS=a=b\0\0"),
            env(&[
                ("RUSTFS_ADDRESS", ":9000"),
                ("RUSTFS_SERVER_DOMAINS", "a=b")
            ])
        );
        assert_eq!(
            read_key_file("RUSTFS_SECRET_KEY_FILE", "/secret", b"file-secret\r\n").unwrap(),
            "file-secret"
        );
        assert!(read_key_file("RUSTFS_SECRET_KEY_FILE", "/secret", b"\n").is_err());
        assert_eq!(http_url("[::1]:9000".parse().unwrap()), "http://[::1]:9000");
        assert_eq!(
            http_url("127.0.0.1:9000".parse().unwrap()),
            "http://127.0.0.1:9000"
        );
        assert_eq!(
            parse_cmdline(b"/usr/bin/rustfs\0--console-address\0\0/data\0"),
            ["/usr/bin/rustfs", "--console-address", "", "/data"]
        );
        assert!(parse_cmdline(b"").is_empty());
        assert_eq!(
            published(Err(EndpointError::PortNotPublished { port: CONSOLE_PORT })).unwrap(),
            None
        );
    }

    async fn assert_s3_access(
        connection: &RustFSConnectionInfo,
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let client = build_s3_client(
            connection.s3_endpoint(),
            connection.credentials().access_key(),
            connection.credentials().secret_key(),
            connection.region(),
        )
        .await;
        client.list_buckets().send().await?;
        Ok(())
    }

    #[tokio::test]
    async fn connection_info_reflects_typed_settings(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_credentials("info-access-key", "info-secret-key")
            .with_region("eu-west-1")
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(
            connection.s3_endpoint(),
            format!("http://{}", node.get_endpoint(API_PORT).await?)
        );
        assert_eq!(
            connection.console_endpoint(),
            Some(format!("http://{}", node.get_endpoint(CONSOLE_PORT).await?).as_str())
        );
        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("info-access-key", "info-secret-key")
        );
        assert_eq!(connection.region(), "eu-west-1");
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_uses_environment_overrides(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_credentials("typed-access-key", "typed-secret-key")
            .with_env_var("RUSTFS_ACCESS_KEY", "override-access-key")
            .with_env_var("RUSTFS_SECRET_KEY", "override-secret-key")
            .with_env_var("RUSTFS_REGION", "ap-south-1")
            .with_env_var("RUSTFS_CONSOLE_ENABLE", "false")
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("override-access-key", "override-secret-key")
        );
        assert_eq!(connection.region(), "ap-south-1");
        assert_eq!(connection.console_endpoint(), None);
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_reads_credential_files(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_copy_to(
                "/run/secrets/rustfs_access_key",
                b"file-access-key\n".to_vec(),
            )
            .with_copy_to(
                "/run/secrets/rustfs_secret_key",
                b"file-secret-key\n".to_vec(),
            )
            .with_env_var("RUSTFS_ACCESS_KEY_FILE", "/run/secrets/rustfs_access_key")
            .with_env_var("RUSTFS_SECRET_KEY_FILE", "/run/secrets/rustfs_secret_key")
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("file-access-key", "file-secret-key")
        );
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_reads_credential_aliases(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_env_var("MINIO_ROOT_USER", "minio-user")
            .with_env_var("MINIO_ROOT_PASSWORD", "minio-password")
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("minio-user", "minio-password")
        );
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_without_published_console(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_mapped_port(0, API_PORT)
            .start()
            .await?;
        assert!(node.image().console_enabled());
        assert!(matches!(
            node.get_endpoint(CONSOLE_PORT).await,
            Err(EndpointError::PortNotPublished { .. })
        ));

        let connection = RustFSConnectionInfo::from_async_container(&node).await?;
        assert_eq!(connection.console_endpoint(), None);
        assert_eq!(
            connection.s3_endpoint(),
            format!("http://{}", node.get_endpoint(API_PORT).await?)
        );
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_uses_server_flags() -> Result<(), Box<dyn std::error::Error + 'static>>
    {
        let node = RustFS::default()
            .with_credentials("typed-access-key", "typed-secret-key")
            .with_region("us-east-1")
            .with_console_enabled(false)
            .with_cmd([
                "--access-key",
                "cli-access-key",
                "--secret-key=cli-secret-key",
                "--region",
                "eu-west-1",
                "--console-enable",
                "/data",
            ])
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("cli-access-key", "cli-secret-key")
        );
        assert_eq!(connection.region(), "eu-west-1");
        let console = connection
            .console_endpoint()
            .expect("--console-enable overrides RUSTFS_CONSOLE_ENABLE=false");
        // Any HTTP response shows the console is listening.
        reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(console)
            .send()
            .await?;
        assert_s3_access(&connection).await
    }

    #[tokio::test]
    async fn connection_info_with_blank_console_address(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        let node = RustFS::default()
            .with_cmd(["--console-address", " ", "/data"])
            .start()
            .await?;
        let connection = RustFSConnectionInfo::from_async_container(&node).await?;

        assert_eq!(connection.console_endpoint(), None);
        // The port is still published, but RustFS does not listen on it.
        let console = format!("http://{}", node.get_endpoint(CONSOLE_PORT).await?);
        let response = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?
            .get(console)
            .send()
            .await;
        assert!(response.is_err(), "console answered: {response:?}");
        assert_s3_access(&connection).await
    }

    #[cfg(feature = "blocking")]
    #[test]
    fn connection_info_from_sync_container() -> Result<(), Box<dyn std::error::Error + 'static>> {
        use testcontainers::runners::SyncRunner;

        let node = SyncRunner::start(
            RustFS::default().with_credentials("sync-access-key", "sync-secret-key"),
        )?;
        let connection = RustFSConnectionInfo::from_container(&node)?;
        assert_eq!(
            connection.s3_endpoint(),
            format!("http://{}", node.get_endpoint(API_PORT)?)
        );
        assert!(connection.console_endpoint().is_some());
        assert_eq!(
            connection.credentials(),
            &RustFSCredentials::new("sync-access-key", "sync-secret-key")
        );
        assert_eq!(connection.region(), DEFAULT_REGION);

        let status =
            reqwest::blocking::get(format!("{}/health/ready", connection.s3_endpoint()))?.status();
        assert_eq!(status, reqwest::StatusCode::OK);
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
