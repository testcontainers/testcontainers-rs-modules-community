use testcontainers::{
    core::{ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "scylladb/scylla";
const TAG: &str = "2025.1.0";

/// Module to work with [`ScyllaDB`] inside of tests.
///
/// This module is based on the official [`ScyllaDB docker image`].
///
/// When connecting from the host, configure the driver's address translator as shown below.
/// ScyllaDB advertises its container IP in cluster metadata; that address must be translated
/// to the published endpoint for connections through Docker's port mapping. This example
/// uses one node on the default bridge network. A multi-node cluster needs a mapping for
/// each node.
///
/// # Example
/// ```
/// use std::{collections::HashMap, net::SocketAddr, sync::Arc};
///
/// use scylla::client::{session::Session, session_builder::SessionBuilder};
/// use testcontainers_modules::{scylladb::ScyllaDB, testcontainers::runners::AsyncRunner};
///
/// #[tokio::test]
/// async fn default_scylladb() -> Result<(), Box<dyn std::error::Error + 'static>> {
///     let image = ScyllaDB::default();
///     let instance = image.start().await?;
///     let endpoint = instance.get_endpoint(9042).await?;
///     // The driver uses the contact point's port for addresses discovered in metadata.
///     let advertised = SocketAddr::new(instance.get_bridge_ip_address().await?, endpoint.port());
///     let translations = HashMap::from([(advertised, endpoint)]);
///     let session: Session = SessionBuilder::new()
///         .known_node_addr(endpoint)
///         .address_translator(Arc::new(translations))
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
pub struct ScyllaDB {}

impl Image for ScyllaDB {
    fn name(&self) -> &str {
        NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::from_tag(TAG)
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::message_on_stderr("init - serving")]
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, net::SocketAddr, sync::Arc};

    use scylla::client::{session::Session, session_builder::SessionBuilder};
    use testcontainers::runners::AsyncRunner;

    use super::*;

    #[tokio::test]
    async fn scylladb_select_version() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let image = ScyllaDB::default();
        let instance = image.start().await?;
        let endpoint = instance.get_endpoint(9042).await?;
        let advertised = SocketAddr::new(instance.get_bridge_ip_address().await?, endpoint.port());
        let translations = HashMap::from([(advertised, endpoint)]);
        let session: Session = SessionBuilder::new()
            .known_node_addr(endpoint)
            .address_translator(Arc::new(translations))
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
}
