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
#[derive(Clone, Debug, Default)]
pub struct ScyllaDB {
    host_entrypoint: Option<CopyToContainer>,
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
        let command = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            format!(
                r#"set -eu
while [ ! -p {HOST_ADDRESS_PIPE} ]; do sleep 0.1; done
(printf '%s\n' "$1" > {HOST_ADDRESS_PIPE}) &
writer=$!
trap 'kill "$writer" 2>/dev/null || true; wait "$writer" 2>/dev/null || true' EXIT
until cqlsh --connect-timeout=2 --request-timeout=2 -e 'SELECT release_version FROM system.local' >/dev/null 2>&1; do
    sleep 0.2
done"#
            ),
            "configure-scylla-host-access".to_owned(),
            endpoint.ip().to_string(),
        ];
        // Probe the current process; historical container logs can match after a restart.
        Ok(vec![
            ExecCommand::new(command).with_cmd_ready_condition(CmdWaitFor::exit_code(0))
        ])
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
}
