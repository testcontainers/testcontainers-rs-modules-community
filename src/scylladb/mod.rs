use std::{fmt, time::Duration};

use testcontainers::{
    core::{CmdWaitFor, ContainerPort, ContainerState, ExecCommand, ImageSelection, WaitFor},
    CopyTargetOptions, CopyToContainer, Image, TestcontainersError,
};

const NAME: &str = "scylladb/scylla";
const TAG: &str = "2025.1.0";
const CQL_PORT: ContainerPort = ContainerPort::Tcp(9042);
const HOST_ENTRYPOINT: &str = "/tmp/testcontainers-scylla-entrypoint.sh";
const HOST_ADDRESS_PIPE: &str = "/tmp/testcontainers-scylla-host-address.pipe";
const HOST_ENTRYPOINT_SCRIPT: &[u8] = br#"#!/bin/sh
set -eu
pipe=/tmp/testcontainers-scylla-host-address.pipe
if [ ! -p "$pipe" ]; then mkfifo "$pipe"; fi
read -r host_address < "$pipe"
exec /docker-entrypoint.py --broadcast-rpc-address "$host_address" "$@"
"#;

/// Module to work with [`ScyllaDB`] inside of tests.
///
/// This module is based on the official [`ScyllaDB docker image`].
///
/// Use [`ScyllaDB::with_host_access`] for clients running in the test process. By default,
/// ScyllaDB advertises its container address for clients on the Docker network.
///
/// # Example
/// ```
/// use scylla::client::{session::Session, session_builder::SessionBuilder};
/// use testcontainers_modules::{scylladb::ScyllaDB, testcontainers::runners::AsyncRunner};
///
/// #[tokio::test]
/// async fn default_scylladb() -> Result<(), Box<dyn std::error::Error + 'static>> {
///     let image = ScyllaDB::default().with_host_access();
///     let instance = image.start().await?;
///     let endpoint = instance.get_endpoint(9042).await?;
///     let session: Session = SessionBuilder::new()
///         .known_node_addr(endpoint)
///         .build()
///         .await?;
///
///     let prepared_statement = session
///         .prepare("SELECT release_version FROM system.local")
///         .await?;
///     let rows = session
///         .execute_unpaged(&prepared_statement, &[])
///         .await?
///         .into_rows_result()?;
///     let (version,) = rows.single_row::<(String,)>()?;
///     assert_eq!(version, "3.0.8");
///     Ok(())
/// }
/// ```
///
/// [`ScyllaDB`]: https://www.scylladb.com/
/// [`ScyllaDB docker image`]: https://hub.docker.com/r/scylladb/scylla
#[derive(Clone, Debug)]
pub struct ScyllaDB {
    host_entrypoint: Option<CopyToContainer>,
    readiness_credentials: Option<ReadinessCredentials>,
    readiness_timeout: Duration,
}

#[derive(Clone)]
struct ReadinessCredentials {
    username: String,
    password: String,
}

impl fmt::Debug for ReadinessCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadinessCredentials")
            .finish_non_exhaustive()
    }
}

impl Default for ScyllaDB {
    fn default() -> Self {
        Self {
            host_entrypoint: None,
            readiness_credentials: None,
            readiness_timeout: Duration::from_secs(120),
        }
    }
}

impl ScyllaDB {
    /// Advertises the Docker host's address to clients running in the test process.
    ///
    /// Resolves the published CQL endpoint during startup and configures ScyllaDB's
    /// `broadcast_rpc_address` before the service starts. Clients can use
    /// `get_endpoint(9042)` without a driver-specific address translator. Startup
    /// waits until a CQL query succeeds, including after a container restart.
    ///
    /// This mode is intended for a single node accessed through Docker's published
    /// port. Clients in another container may need the default container address
    /// instead. It does not configure routing for a multi-node cluster.
    ///
    /// Additional ScyllaDB arguments can be passed with `ImageExt::with_cmd`.
    pub fn with_host_access(mut self) -> Self {
        self.host_entrypoint = Some(CopyToContainer::new(
            HOST_ENTRYPOINT_SCRIPT,
            CopyTargetOptions::new(HOST_ENTRYPOINT).with_mode(0o755),
        ));
        self
    }

    /// Sets credentials for the CQL readiness query in host-access mode.
    ///
    /// This configures the probe only; enable authentication separately with
    /// ScyllaDB arguments such as `--authenticator PasswordAuthenticator`.
    pub fn with_readiness_credentials(
        mut self,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        self.readiness_credentials = Some(ReadinessCredentials {
            username: username.into(),
            password: password.into(),
        });
        self
    }

    /// Bounds the address handshake and CQL readiness query on every host-access start.
    ///
    /// Defaults to 120 seconds, including on `ContainerAsync::start()` after a stop.
    /// The initial runner startup is also subject to `ImageExt::with_startup_timeout`.
    /// Durations below one millisecond are rounded up to one millisecond.
    pub fn with_readiness_timeout(mut self, timeout: Duration) -> Self {
        self.readiness_timeout = timeout;
        self
    }
}

impl Image for ScyllaDB {
    fn name(&self) -> &str {
        NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::from_tag(TAG)
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        if self.host_entrypoint.is_some() {
            // The hook supplies the advertised address before ScyllaDB can start.
            vec![]
        } else {
            vec![WaitFor::message_on_stderr("init - serving")]
        }
    }

    fn entrypoint(&self) -> Option<&str> {
        self.host_entrypoint.as_ref().map(|_| HOST_ENTRYPOINT)
    }

    fn copy_to_sources(&self) -> impl IntoIterator<Item = &CopyToContainer> {
        self.host_entrypoint.iter()
    }

    async fn exec_after_start_async(
        &self,
        cs: ContainerState,
    ) -> Result<Vec<ExecCommand>, TestcontainersError> {
        if self.host_entrypoint.is_none() {
            return Ok(vec![]);
        }
        let endpoint = cs
            .endpoint(CQL_PORT)
            .await
            .map_err(TestcontainersError::other)?;
        // A FIFO rendezvous supplies the address to this entrypoint invocation only.
        // Write in the background so start() also works on an already running container.
        let timeout = self.readiness_timeout.max(Duration::from_millis(1));
        let command = vec![
            "timeout".to_owned(),
            "--kill-after=2s".to_owned(),
            format!("{}.{:09}s", timeout.as_secs(), timeout.subsec_nanos()),
            "sh".to_owned(),
            "-c".to_owned(),
            format!(
                r#"set -eu
while [ ! -p {HOST_ADDRESS_PIPE} ]; do sleep 0.1; done
(printf '%s\n' "$1" > {HOST_ADDRESS_PIPE}) &
writer=$!
trap 'kill "$writer" 2>/dev/null || true; wait "$writer" 2>/dev/null || true' EXIT
trap 'exit 124' TERM INT HUP
set -- --connect-timeout=2 --request-timeout=2 -e 'SELECT release_version FROM system.local'
if [ "${{SCYLLA_READINESS_USERNAME+x}}" = x ]; then
    set -- "$@" --username "$SCYLLA_READINESS_USERNAME" --password "$SCYLLA_READINESS_PASSWORD"
fi
until cqlsh "$@" >/dev/null 2>&1; do
    sleep 0.2
done"#
            ),
            "configure-scylla-host-access".to_owned(),
            endpoint.ip().to_string(),
        ];
        // Probe the current process; historical container logs can match after a restart.
        let mut command =
            ExecCommand::new(command).with_cmd_ready_condition(CmdWaitFor::exit_code(0));
        if let Some(credentials) = &self.readiness_credentials {
            command = command.with_env_vars([
                ("SCYLLA_READINESS_USERNAME", credentials.username.as_str()),
                ("SCYLLA_READINESS_PASSWORD", credentials.password.as_str()),
            ]);
        }
        Ok(vec![command])
    }
}

#[cfg(test)]
mod tests {
    use scylla::client::{session::Session, session_builder::SessionBuilder};
    use testcontainers::{runners::AsyncRunner, GenericImage, ImageExt};

    use super::*;

    #[tokio::test]
    async fn scylladb_select_version() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let instance = ScyllaDB::default()
            .with_host_access()
            .with_cmd(["--smp", "1"])
            .start()
            .await?;
        let endpoint = instance.get_endpoint(9042).await?;
        let session: Session = SessionBuilder::new()
            .known_node_addr(endpoint)
            .build()
            .await?;

        let prepared_statement = session
            .prepare("SELECT release_version FROM system.local")
            .await?;
        let rows = session
            .execute_unpaged(&prepared_statement, &[])
            .await?
            .into_rows_result()?;
        let (version,) = rows.single_row::<(String,)>()?;
        assert_eq!(version, "3.0.8");
        Ok(())
    }

    #[tokio::test]
    async fn scylladb_from_another_container() -> Result<(), Box<dyn std::error::Error>> {
        let network = format!(
            "scylla-client-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let _server = ScyllaDB::default()
            .with_cmd(["--smp", "1"])
            .with_network((&network, ["scylla"]))
            .start()
            .await?;
        let client = GenericImage::new(NAME, TAG)
            .with_entrypoint("sh")
            .with_cmd(["-c", "sleep infinity"])
            .with_network(&network)
            .start()
            .await?;
        let mut result = client
            .exec(
                ExecCommand::new([
                    "cqlsh",
                    "scylla",
                    "9042",
                    "-e",
                    "SELECT release_version FROM system.local",
                ])
                .with_cmd_ready_condition(CmdWaitFor::exit_code(0)),
            )
            .await?;
        let stdout = String::from_utf8(result.stdout_to_vec().await?)?;
        assert!(stdout.contains("3.0.8"), "unexpected CQL result: {stdout}");
        Ok(())
    }

    #[tokio::test]
    async fn scylladb_host_access_after_restart() -> Result<(), Box<dyn std::error::Error>> {
        let instance = ScyllaDB::default()
            .with_host_access()
            .with_cmd(["--smp", "1"])
            .start()
            .await?;
        // Starting an already running container must not leave a blocked FIFO writer.
        instance.start().await?;
        instance.stop().await?;
        instance.start().await?;
        let session = SessionBuilder::new()
            .known_node_addr(instance.get_endpoint(9042).await?)
            .build()
            .await?;
        let rows = session
            .query_unpaged("SELECT release_version FROM system.local", &[])
            .await?
            .into_rows_result()?;
        let (version,) = rows.single_row::<(String,)>()?;
        assert_eq!(version, "3.0.8");
        Ok(())
    }

    #[tokio::test]
    async fn scylladb_host_access_with_authentication() -> Result<(), Box<dyn std::error::Error>> {
        let logs = crate::test_utils::ContainerLogs::default();
        let instance = logs.report_on_error(
            ScyllaDB::default()
                .with_host_access()
                .with_readiness_credentials("cassandra", "cassandra")
                .with_cmd(["--smp", "1", "--authenticator", "PasswordAuthenticator"])
                .with_log_consumer(logs.consumer())
                .start()
                .await,
        )?;
        let session = SessionBuilder::new()
            .known_node_addr(instance.get_endpoint(9042).await?)
            .user("cassandra", "cassandra")
            .build()
            .await?;
        let rows = session
            .query_unpaged("SELECT release_version FROM system.local", &[])
            .await?
            .into_rows_result()?;
        let (version,) = rows.single_row::<(String,)>()?;
        assert_eq!(version, "3.0.8");
        Ok(())
    }

    #[tokio::test]
    async fn scylladb_host_readiness_timeout() -> Result<(), Box<dyn std::error::Error>> {
        let instance = ScyllaDB::default()
            .with_host_access()
            .with_cmd(["--smp", "1"])
            .start()
            .await?;
        instance
            .exec(
                ExecCommand::new(["nodetool", "disablebinary"])
                    .with_cmd_ready_condition(CmdWaitFor::exit_code(0)),
            )
            .await?;
        let image = ScyllaDB::default()
            .with_host_access()
            .with_readiness_timeout(Duration::from_secs(2));
        // Run the same hook used by subsequent start(), without shortening initial startup.
        for pipe_available in [true, false] {
            if !pipe_available {
                instance
                    .exec(
                        ExecCommand::new(["rm", HOST_ADDRESS_PIPE])
                            .with_cmd_ready_condition(CmdWaitFor::exit_code(0)),
                    )
                    .await?;
            }
            let state = ContainerState::from_container(&instance).await?;
            for command in image.exec_after_start_async(state).await? {
                let result =
                    tokio::time::timeout(Duration::from_secs(10), instance.exec(command)).await?;
                assert!(matches!(
                    result,
                    Err(TestcontainersError::Exec(
                        testcontainers::core::error::ExecError::ExitCodeMismatch {
                            actual: 124,
                            ..
                        }
                    ))
                ));
            }
        }
        Ok(())
    }
}
