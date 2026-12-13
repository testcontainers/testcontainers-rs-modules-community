use std::{borrow::Cow, collections::HashMap};

use testcontainers::{
    core::{ContainerPort, ContainerState, ExecCommand, ImageSelection, WaitFor},
    Image,
};

const NAME: &str = "confluentinc/cp-kafka";
const TAG: &str = "6.1.1";
/// Port that the [`Kafka`] part of the container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Kafka`]: https://kafka.apache.org/
pub const KAFKA_PORT: ContainerPort = ContainerPort::Tcp(9093);
/// Port that the [`Zookeeper`] part of the container has internally
/// Can be rebound externally via [`testcontainers::core::ImageExt::with_mapped_port`]
///
/// [`Zookeeper`]: https://zookeeper.apache.org/
pub const ZOOKEEPER_PORT: ContainerPort = ContainerPort::Tcp(2181);

/// The default Replication Factor to use.
pub const DEFAULT_INTERNAL_TOPIC_RF: usize = 1;

/// The default cluster id to use.
pub const DEFAULT_CLUSTER_ID: &str = "5L6g3nShT-eMCtK--X86sw";

/// The default broker id.
pub const DEFAULT_BROKER_ID: usize = 1;

/// Module to work with [`Apache Kafka`] inside of tests.
///
/// Starts an instance of Kafka based on the official [`Confluent Kafka docker image`].
///
/// This module provides a local Kafka instance with an embedded Zookeeper for testing purposes.
/// The container exposes port 9093 for Kafka ([`KAFKA_PORT`]) and port 2181 for Zookeeper
/// ([`ZOOKEEPER_PORT`]) by default.
///
/// The Kafka instance is pre-configured with:
/// - Single broker setup (broker ID: 1)
/// - Embedded Zookeeper
/// - PLAINTEXT security protocol
/// - Auto-created topics with replication factor 1
///
/// # Example
/// ```
/// use testcontainers_modules::{kafka::Kafka, testcontainers::runners::SyncRunner};
///
/// let kafka_instance = Kafka::default().start().unwrap();
/// let endpoint = kafka_instance.get_endpoint(9093).unwrap();
///
/// // Use the Kafka bootstrap server at {endpoint}
/// ```
///
/// [`Apache Kafka`]: https://kafka.apache.org/
/// [`Confluent Kafka docker image`]: https://hub.docker.com/r/confluentinc/cp-kafka
#[derive(Debug, Clone)]
pub struct Kafka {
    env_vars: HashMap<String, String>,
    broker_hostname: String,
}

impl Default for Kafka {
    fn default() -> Self {
        let mut env_vars = HashMap::new();

        env_vars.insert(
            "KAFKA_ZOOKEEPER_CONNECT".to_owned(),
            format!("localhost:{}", ZOOKEEPER_PORT.as_u16()),
        );
        env_vars.insert(
            "KAFKA_LISTENERS".to_owned(),
            format!(
                "PLAINTEXT://0.0.0.0:{port},BROKER://0.0.0.0:9092",
                port = KAFKA_PORT.as_u16(),
            ),
        );
        env_vars.insert(
            "KAFKA_LISTENER_SECURITY_PROTOCOL_MAP".to_owned(),
            "BROKER:PLAINTEXT,PLAINTEXT:PLAINTEXT".to_owned(),
        );
        env_vars.insert(
            "KAFKA_INTER_BROKER_LISTENER_NAME".to_owned(),
            "BROKER".to_owned(),
        );
        env_vars.insert(
            "KAFKA_ADVERTISED_LISTENERS".to_owned(),
            format!(
                "PLAINTEXT://localhost:{port},BROKER://localhost:9092",
                port = KAFKA_PORT.as_u16(),
            ),
        );
        env_vars.insert("KAFKA_BROKER_ID".to_owned(), DEFAULT_BROKER_ID.to_string());
        env_vars.insert(
            "KAFKA_OFFSETS_TOPIC_REPLICATION_FACTOR".to_owned(),
            DEFAULT_INTERNAL_TOPIC_RF.to_string(),
        );
        env_vars.insert("CLUSTER_ID".to_owned(), DEFAULT_CLUSTER_ID.to_owned());

        Self {
            env_vars,
            broker_hostname: "localhost".to_string(),
        }
    }
}

impl Kafka {
    /// Sets the hostname advertised to peer containers on the `BROKER` listener.
    ///
    /// The hostname defaults to `localhost`. Peer clients connect on port `9092`.
    /// The hostname must resolve on the broker's Docker network. Use
    /// [`ImageExt::with_network`](testcontainers::ImageExt::with_network) and
    /// [`ImageExt::with_container_name`](testcontainers::ImageExt::with_container_name)
    /// to place the broker and its peers on the same network and name the broker.
    /// Host clients still connect through the mapped host port.
    /// The last call replaces the previous hostname.
    ///
    /// # Example
    /// ```
    /// use testcontainers_modules::{kafka::Kafka, testcontainers::ImageExt};
    ///
    /// let kafka = Kafka::default()
    ///     .with_broker_hostname("kafka")
    ///     .with_network("kafka-network")
    ///     .with_container_name("kafka");
    /// ```
    pub fn with_broker_hostname(mut self, hostname: impl Into<String>) -> Self {
        self.broker_hostname = hostname.into();
        self.env_vars.insert(
            "KAFKA_ADVERTISED_LISTENERS".to_owned(),
            format!(
                "PLAINTEXT://localhost:{},BROKER://{}:9092",
                KAFKA_PORT.as_u16(),
                self.broker_hostname
            ),
        );

        self
    }
}

impl Image for Kafka {
    fn name(&self) -> &str {
        NAME
    }

    fn image_selection(&self) -> ImageSelection {
        ImageSelection::from_tag(TAG)
    }

    fn ready_conditions(&self) -> Vec<WaitFor> {
        vec![WaitFor::message_on_stdout("Creating new log file")]
    }

    fn env_vars(
        &self,
    ) -> impl IntoIterator<Item = (impl Into<Cow<'_, str>>, impl Into<Cow<'_, str>>)> {
        &self.env_vars
    }

    fn cmd(&self) -> impl IntoIterator<Item = impl Into<Cow<'_, str>>> {
        vec![
            "/bin/bash".to_owned(),
            "-c".to_owned(),
            format!(
                r#"
echo 'clientPort={ZOOKEEPER_PORT}' > zookeeper.properties;
echo 'dataDir=/var/lib/zookeeper/data' >> zookeeper.properties;
echo 'dataLogDir=/var/lib/zookeeper/log' >> zookeeper.properties;
zookeeper-server-start zookeeper.properties &
. /etc/confluent/docker/bash-config &&
/etc/confluent/docker/configure &&
/etc/confluent/docker/launch"#,
                ZOOKEEPER_PORT = ZOOKEEPER_PORT.as_u16()
            ),
        ]
    }

    fn expose_ports(&self) -> &[ContainerPort] {
        &[KAFKA_PORT]
    }

    async fn exec_after_start_async(
        &self,
        cs: ContainerState,
    ) -> Result<Vec<ExecCommand>, testcontainers::TestcontainersError> {
        let endpoint = cs
            .endpoint(KAFKA_PORT)
            .await
            .map_err(testcontainers::TestcontainersError::other)?;
        let mut commands = vec![];
        let cmd = vec![
            "kafka-configs".to_string(),
            "--alter".to_string(),
            "--bootstrap-server".to_string(),
            "0.0.0.0:9092".to_string(),
            "--entity-type".to_string(),
            "brokers".to_string(),
            "--entity-name".to_string(),
            "1".to_string(),
            "--add-config".to_string(),
            format!(
                "advertised.listeners=[PLAINTEXT://{},BROKER://{}:9092]",
                endpoint, self.broker_hostname
            ),
        ];
        let ready_conditions = vec![WaitFor::message_on_stdout(
            "Checking need to trigger auto leader balancing",
        )];
        commands.push(ExecCommand::new(cmd).with_container_ready_conditions(ready_conditions));
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use std::{borrow::Cow, time::Duration};

    use futures::StreamExt;
    use rdkafka::{
        consumer::{Consumer, StreamConsumer},
        producer::{FutureProducer, FutureRecord},
        ClientConfig, Message,
    };
    use testcontainers::{runners::AsyncRunner, Image, ImageExt};

    use crate::kafka;

    #[test]
    fn with_broker_hostname_updates_advertised_listeners() {
        let image = kafka::Kafka::default()
            .with_broker_hostname("first")
            .with_broker_hostname("kafka");
        let advertised_listeners = image
            .env_vars()
            .into_iter()
            .find_map(|(name, value)| {
                let name: Cow<'_, str> = name.into();
                if name == "KAFKA_ADVERTISED_LISTENERS" {
                    let value: Cow<'_, str> = value.into();
                    Some(value.into_owned())
                } else {
                    None
                }
            })
            .expect("KAFKA_ADVERTISED_LISTENERS must be set");

        assert_eq!(
            advertised_listeners,
            "PLAINTEXT://localhost:9093,BROKER://kafka:9092"
        );
    }

    #[tokio::test]
    async fn produce_and_consume_messages_with_peer(
    ) -> Result<(), Box<dyn std::error::Error + 'static>> {
        kafka::tests::produce_and_consume_messages_with_peer(
            "confluent-6-1-1",
            kafka::KAFKA_PORT,
            9092,
            |hostname| {
                kafka::Kafka::default()
                    .with_broker_hostname(hostname)
                    .with_tag("6.1.1")
            },
        )
        .await
    }

    #[tokio::test]
    async fn produce_and_consume_messages() -> Result<(), Box<dyn std::error::Error + 'static>> {
        let _ = pretty_env_logger::try_init();
        let kafka_node = kafka::Kafka::default().start().await?;

        let bootstrap_servers = kafka_node
            .get_endpoint(kafka::KAFKA_PORT)
            .await?
            .to_string();

        let producer = ClientConfig::new()
            .set("bootstrap.servers", &bootstrap_servers)
            .set("message.timeout.ms", "5000")
            .create::<FutureProducer>()
            .expect("Failed to create Kafka FutureProducer");

        let consumer = ClientConfig::new()
            .set("group.id", "testcontainer-rs")
            .set("bootstrap.servers", &bootstrap_servers)
            .set("session.timeout.ms", "6000")
            .set("enable.auto.commit", "false")
            .set("auto.offset.reset", "earliest")
            .create::<StreamConsumer>()
            .expect("Failed to create Kafka StreamConsumer");

        let topic = "test-topic";

        let number_of_messages_to_produce = 5_usize;
        let expected: Vec<String> = (0..number_of_messages_to_produce)
            .map(|i| format!("Message {i}"))
            .collect();

        for (i, message) in expected.iter().enumerate() {
            producer
                .send(
                    FutureRecord::to(topic)
                        .payload(message)
                        .key(&format!("Key {i}")),
                    Duration::from_secs(0),
                )
                .await
                .unwrap();
        }

        consumer
            .subscribe(&[topic])
            .expect("Failed to subscribe to a topic");

        let mut message_stream = consumer.stream();
        for produced in expected {
            let borrowed_message =
                tokio::time::timeout(Duration::from_secs(10), message_stream.next())
                    .await
                    .unwrap()
                    .unwrap();

            assert_eq!(
                produced,
                borrowed_message
                    .unwrap()
                    .payload_view::<str>()
                    .unwrap()
                    .unwrap()
            );
        }

        Ok(())
    }
}
