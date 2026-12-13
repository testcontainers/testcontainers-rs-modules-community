use std::borrow::Cow;

use testcontainers::{
    core::{wait::HttpWaitStrategy, ContainerPort, ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "google/cloud-sdk";
const TAG: &str = "531.0.0-emulators";
const DIGEST: &str = "sha256:5a8ed4f4450647bd0cc1e5aa4f581a13e4f71953b7b81e4995678cf92437473a";

const HOST: &str = "0.0.0.0";
/// Port that the [`Bigtable`] emulator container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Bigtable`]: https://cloud.google.com/bigtable
pub const BIGTABLE_PORT: u16 = 8086;
/// Port that the [`Datastore`] emulator container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Datastore`]: https://cloud.google.com/datastore
pub const DATASTORE_PORT: u16 = 8081;
/// Port that the [`Firestore`] emulator container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Firestore`]: https://cloud.google.com/firestore
pub const FIRESTORE_PORT: u16 = 8080;
/// Port that the [`Pub/Sub`] emulator container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Pub/Sub`]: https://cloud.google.com/pubsub
pub const PUBSUB_PORT: u16 = 8085;
/// Port that the [`Spanner`] emulator container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Spanner`]: https://cloud.google.com/spanner
#[deprecated(note = "use `SPANNER_GRPC_PORT` instead")]
pub const SPANNER_PORT: u16 = SPANNER_GRPC_PORT;
/// Port that the [`Spanner`] emulator container has internally (gRPC)
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Spanner`]: https://cloud.google.com/spanner
pub const SPANNER_GRPC_PORT: u16 = 9010;
/// Port that the [`Spanner`] emulator container has internally (REST)
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Spanner`]: https://cloud.google.com/spanner
pub const SPANNER_REST_PORT: u16 = 9020;

/// Configuration for Google Cloud SDK emulator command-line arguments.
///
/// This struct specifies which Google Cloud service emulator to run and
/// the network configuration for the emulator.
#[derive(Debug, Clone)]
struct CloudSdkCmd {
    host: String,
    port: u16,
    emulator: Emulator,
    additional_args: Vec<String>,
}

/// The emulator used by the sdk
#[derive(Debug, Clone, Eq, PartialEq)]
enum Emulator {
    Bigtable,
    Datastore,
    Firestore,
    /// Cloud Pub/Sub emulator for messaging service testing.
    PubSub,
    /// Cloud Spanner emulator for globally distributed relational database testing.
    Spanner,
}

impl IntoIterator for &CloudSdkCmd {
    type Item = String;
    type IntoIter = <Vec<String> as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        let emulator = match self.emulator {
            Emulator::Bigtable => "bigtable",
            Emulator::Datastore => "datastore",
            Emulator::Firestore => "firestore",
            Emulator::PubSub => "pubsub",
            Emulator::Spanner => "spanner",
        };
        let mut args = vec![
            "gcloud".to_owned(),
            "beta".to_owned(),
            "emulators".to_owned(),
            emulator.to_owned(),
            "start".to_owned(),
        ];
        args.push("--host-port".to_owned());
        args.push(format!("{}:{}", self.host, self.port));
        args.extend(self.additional_args.iter().cloned());

        args.into_iter()
    }
}

/// Module to work with Google Cloud SDK emulators inside of tests.
///
/// Starts an instance of the Google Cloud SDK emulators based on the official
/// [`Google Cloud SDK docker image`]. This module provides local emulators for
/// various Google Cloud services including Bigtable, Datastore, Firestore, Pub/Sub,
/// and Spanner. The default image is version 531.0.0-emulators, pinned by digest.
///
/// # Example
/// ```
/// use testcontainers_modules::{
///     google_cloud_sdk_emulators::{CloudSdk, SPANNER_GRPC_PORT, SPANNER_REST_PORT},
///     testcontainers::runners::AsyncRunner,
/// };
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let spanner = CloudSdk::spanner().start().await?;
/// let grpc_endpoint = spanner.get_endpoint(SPANNER_GRPC_PORT).await?;
/// let rest_url = format!("http://{}", spanner.get_endpoint(SPANNER_REST_PORT).await?);
///
/// // Use grpc_endpoint for gRPC clients or rest_url for HTTP requests.
/// # Ok(())
/// # }
/// ```
///
/// [`Google Cloud SDK docker image`]: https://hub.docker.com/r/google/cloud-sdk
#[derive(Debug, Clone)]
pub struct CloudSdk {
    exposed_ports: Vec<ContainerPort>,
    ready_conditions: Vec<WaitFor>,
    cmd: CloudSdkCmd,
}

impl Image for CloudSdk {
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
        self.ready_conditions.clone()
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        &self.cmd
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &self.exposed_ports
    }
}

impl CloudSdk {
    fn new(
        port: u16,
        additional_port: Option<u16>,
        additional_args: Vec<String>,
        emulator: Emulator,
        ready_condition: WaitFor,
    ) -> Self {
        let cmd = CloudSdkCmd {
            host: HOST.to_owned(),
            port,
            additional_args,
            emulator,
        };
        let mut exposed_ports = vec![ContainerPort::Tcp(port)];
        exposed_ports.extend(additional_port.map(ContainerPort::Tcp));
        Self {
            exposed_ports,
            ready_conditions: vec![ready_condition],
            cmd,
        }
    }

    /// Creates a new CloudSdk instance configured for Cloud Bigtable emulation.
    ///
    /// The Bigtable emulator will be available on port 8086.
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::google_cloud_sdk_emulators::CloudSdk;
    ///
    /// let bigtable = CloudSdk::bigtable();
    /// ```
    pub fn bigtable() -> Self {
        Self::new(
            BIGTABLE_PORT,
            None,
            vec![],
            Emulator::Bigtable,
            WaitFor::message_on_stderr("[bigtable] Cloud Bigtable emulator running on"),
        )
    }

    /// Creates a new CloudSdk instance configured for Cloud Firestore emulation.
    ///
    /// The Firestore emulator will be available on port 8080.
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::google_cloud_sdk_emulators::CloudSdk;
    ///
    /// let firestore = CloudSdk::firestore();
    /// ```
    pub fn firestore() -> Self {
        Self::new(
            FIRESTORE_PORT,
            None,
            vec![],
            Emulator::Firestore,
            WaitFor::message_on_stderr("[firestore] Dev App Server is now running"),
        )
    }

    /// Creates a new CloudSdk instance configured for Cloud Datastore emulation.
    ///
    /// The Datastore emulator will be available on port 8081.
    ///
    /// # Arguments
    /// * `project` - The Google Cloud project ID to use for the Datastore emulator
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::google_cloud_sdk_emulators::CloudSdk;
    ///
    /// let datastore = CloudSdk::datastore("my-test-project");
    /// ```
    pub fn datastore(project: impl Into<String>) -> Self {
        Self::new(
            DATASTORE_PORT,
            None,
            vec!["--project".to_string(), project.into()],
            Emulator::Datastore,
            WaitFor::message_on_stderr("[datastore] Dev App Server is now running"),
        )
    }

    /// Creates a new CloudSdk instance configured for Cloud Pub/Sub emulation.
    ///
    /// The Pub/Sub emulator will be available on port 8085.
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::google_cloud_sdk_emulators::CloudSdk;
    ///
    /// let pubsub = CloudSdk::pubsub();
    /// ```
    pub fn pubsub() -> Self {
        Self::new(
            PUBSUB_PORT,
            None,
            vec![],
            Emulator::PubSub,
            WaitFor::message_on_stderr("[pubsub] INFO: Server started, listening on"),
        )
    }

    /// Creates a new CloudSdk instance configured for Cloud Spanner emulation.
    ///
    /// The Spanner emulator exposes gRPC on port 9010 and REST on port 9020.
    /// Startup waits for both gRPC readiness and a successful REST request.
    /// Read the mapped host addresses with `get_endpoint(SPANNER_GRPC_PORT)`
    /// and `get_endpoint(SPANNER_REST_PORT)` after starting the container.
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::google_cloud_sdk_emulators::CloudSdk;
    ///
    /// let spanner = CloudSdk::spanner();
    /// ```
    pub fn spanner() -> Self {
        let mut image = Self::new(
            SPANNER_GRPC_PORT,
            Some(SPANNER_REST_PORT),
            vec!["--rest-port".to_string(), SPANNER_REST_PORT.to_string()],
            Emulator::Spanner,
            WaitFor::message_on_stderr("Cloud Spanner emulator running"),
        );
        // The gateway logs readiness before binding its REST socket.
        image.ready_conditions.push(WaitFor::http(
            HttpWaitStrategy::new("/v1/projects/test/instances")
                .with_port(ContainerPort::Tcp(SPANNER_REST_PORT))
                .with_expected_status_code(200u16),
        ));
        image
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use crate::{google_cloud_sdk_emulators, testcontainers::runners::SyncRunner};

    const RANDOM_PORTS: Range<u16> = 32768..65535;

    #[test]
    fn bigtable_emulator_expose_port() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = (google_cloud_sdk_emulators::CloudSdk::bigtable()).start()?;
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::BIGTABLE_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        Ok(())
    }

    #[test]
    fn datastore_emulator_expose_port() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = google_cloud_sdk_emulators::CloudSdk::datastore("test").start()?;
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::DATASTORE_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        Ok(())
    }

    #[test]
    fn firestore_emulator_expose_port() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = google_cloud_sdk_emulators::CloudSdk::firestore().start()?;
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::FIRESTORE_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        Ok(())
    }

    #[test]
    fn pubsub_emulator_expose_port() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = google_cloud_sdk_emulators::CloudSdk::pubsub().start()?;
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::PUBSUB_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        Ok(())
    }

    #[test]
    fn spanner_emulator_expose_port() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = google_cloud_sdk_emulators::CloudSdk::spanner().start()?;
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::SPANNER_GRPC_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        let port = node.get_host_port_ipv4(google_cloud_sdk_emulators::SPANNER_REST_PORT)?;
        assert!(RANDOM_PORTS.contains(&port), "Port {port} not found");
        Ok(())
    }

    #[test]
    fn spanner_emulator_expose_rest() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let node = google_cloud_sdk_emulators::CloudSdk::spanner().start()?;
        let endpoint = node.get_endpoint(google_cloud_sdk_emulators::SPANNER_REST_PORT)?;
        let body: serde_json::Value = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()?
            .get(format!("http://{endpoint}/v1/projects/test/instances"))
            .send()?
            .error_for_status()?
            .json()?;
        assert_eq!(body, serde_json::json!({}));
        Ok(())
    }
}
