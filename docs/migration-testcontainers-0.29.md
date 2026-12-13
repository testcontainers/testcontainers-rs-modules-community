# Migrating modules 0.15 to 0.16

Community modules 0.16 move from core 0.27 to core 0.29.2. The minimum Rust
version increases from 1.88 to **1.89**; update development and CI toolchains.

## Dependency alignment

Use `testcontainers_modules::testcontainers` for core types and traits. Both
normal and development dependencies use crates.io `testcontainers = "0.29.2"`.
The Kafka modules require the endpoint API introduced in 0.29.2.
If you also depend on core directly, use the same compatible 0.29 version range.
This allows patch releases such as 0.29.3 while keeping core types aligned.

If upgrading directly from modules 0.15, also account for the Bollard update
in core 0.28: code using Bollard types directly may need adjustment. See the
[core 0.28 release notes](https://github.com/testcontainers/testcontainers-rs/releases/tag/0.28.0).
For core 0.29 API and behavior changes, see the
[0.28 to 0.29 migration guide](https://github.com/testcontainers/testcontainers-rs/blob/main/docs/migration/0.28-to-0.29.md).

## Module builders and image selection

Default image names and tags are retained except for the
[RabbitMQ and Elasticsearch updates](#other-default-image-updates),
[RustFS pin](#rustfs-default-image), [MinIO image source](#minio-default-image),
and [Google Cloud SDK emulator image](#google-cloud-sdk-emulators).
All modules implement
`Image::image_selection()` instead of `Image::tag()`. Existing calls to
`GenericImage::new` and the shared `ImageExt::with_tag` still work, including
`tag@digest` strings. `with_digest` and `with_tag_and_digest` are available on
all modules through the re-exported `ImageExt` trait.

Anvil and Dex no longer implement their own `with_tag` methods. Import
`ImageExt` and configure module-specific settings before selecting an image:

```rust
use testcontainers_modules::{anvil::AnvilNode, testcontainers::ImageExt};

let request = AnvilNode::default()
    .with_chain_id(31337)
    .with_tag("nightly");
```

Common builders return `ContainerRequest<Module>`. To change module settings
afterwards, use `configure_image`:

```rust
use testcontainers_modules::{dex::Dex, testcontainers::ImageExt};

let request = Dex::default()
    .with_tag("v2.42.0")
    .configure_image(|image| image.with_simple_user().with_simple_client());
```

`AnvilNode::latest()` and `Valkey::latest()` now return `ContainerRequest<Self>`
instead of the module itself. Starting them directly still works. Update code
that explicitly expects the module type or calls module-specific setters after
`latest()`:

```rust
use testcontainers_modules::{anvil::AnvilNode, valkey::Valkey};

let anvil = AnvilNode::latest()
    .configure_image(|image| image.with_chain_id(31337));
let valkey = Valkey::latest()
    .configure_image(|image| image.with_valkey_extra_flags("--maxmemory 2mb"));
```

If a function needs to return the module rather than a request, return
`Module::default()` and apply the image selection at the call site.

## Reading the selected image

Replace `image.tag()` with `image.image_selection()` when reading module
defaults. To inspect request overrides such as `with_tag` or `with_digest`, use
`request.image_reference()` or `request.descriptor()` instead of
`request.image()`. The latter still exposes the module and its defaults.

```rust
use testcontainers_modules::{postgres::Postgres, testcontainers::ImageExt};

let request = Postgres::default().with_tag("17-alpine");
assert_eq!(request.descriptor(), "postgres:17-alpine");
```

Selection overrides replace the entire tag/digest selection; the last call
wins. `configure_image` retains request options, including the selection,
networks, aliases, and environment overrides.

## RustFS default image

RustFS now uses release **1.0.7** pinned to a multi-platform image-index digest,
covering amd64 and arm64, instead of `latest`. Readiness uses HTTP 200 from
`/health/ready`; it no longer depends on the server's log wording. Both the API
and console ports are published.

Image updates now require changing the release/digest pin and passing CI.
`ImageExt::with_tag` still provides an explicit override and replaces the whole
selection, including the default digest.

## MinIO default image

MinIO now uses `cgr.dev/chainguard/minio` pinned to a multi-platform image-index
digest for amd64 and arm64. The previous `minio/minio` image is no longer
publicly available on Docker Hub. The module and its integration tests remain
available, and both the API (9000) and console (9001) ports are explicitly
published.

Image overrides such as `with_tag` apply to the new Chainguard repository.
Its public tags differ from the old `RELEASE.*` tags. To use an existing MinIO
image from your own registry, override both the repository and its selection:

```rust
use testcontainers_modules::{minio::MinIO, testcontainers::ImageExt};

let request = MinIO::default()
    .with_name("registry.example.com/minio")
    .with_tag("your-tested-release");
```

`with_tag` and `with_digest` replace the default digest selection. Image updates
require updating the digest and passing the integration tests.

## ScyllaDB client connections

Use `ScyllaDB::default().with_host_access()` when the client runs in the test
process and connects through Docker's published port. The module configures
ScyllaDB's advertised RPC address during startup. Connect using
`get_endpoint(9042)`; a driver-specific address translator is not needed for
this single-node setup.

For authenticated servers, supply the probe credentials with
`with_readiness_credentials(username, password)` as well as configuring the
server's authenticator. Host-access readiness has a 120-second limit on every
start, including restarts; adjust it with `with_readiness_timeout(Duration)`.
The initial runner's `with_startup_timeout` remains an additional limit.

`ScyllaDB::default()` keeps advertising the container address for clients on
the Docker network. Multi-node clusters need their own routing configuration.
Construct the image with `ScyllaDB::default()` instead of the previously
possible empty struct literal `ScyllaDB {}`.

## Google Cloud SDK emulators

The default `google/cloud-sdk` image changes from `362.0.0-emulators` to
`531.0.0-emulators`, pinned by digest. The repository remains on Docker Hub.
To retain an older emulator version, use `ImageExt::with_tag` explicitly.

`CloudSdk::spanner()` now publishes both gRPC (9010) and REST (9020).
Use `SPANNER_GRPC_PORT` or `SPANNER_REST_PORT` with `get_endpoint` for the
corresponding client. `SPANNER_PORT` remains a deprecated alias for the gRPC
port; existing calls continue to work.

`CloudSdkCmd` and `Emulator` are now private implementation details. Use
`CloudSdk::{bigtable, datastore, firestore, pubsub, spanner}` to select an
emulator. For custom startup commands, use `ImageExt::with_cmd` with the full
command, including `gcloud beta emulators ... start` and the desired flags.
`CloudSdk` still implements `Debug` and `Clone`.

## Other default image updates

| Module | Modules 0.15 default | Modules 0.16 default |
| --- | --- | --- |
| RabbitMQ | `rabbitmq:3.8.22-management` | `rabbitmq:4.2-management` |
| Elasticsearch | `docker.elastic.co/elasticsearch/elasticsearch:7.16.1` | `docker.elastic.co/elasticsearch/elasticsearch:7.17.27` |

Check tests and clients that depend on the previous server versions. To retain
an older version, select its tag explicitly with `ImageExt::with_tag`, for
example `RabbitMq::default().with_tag("3.8.22-management")` or
`ElasticSearch::default().with_tag("7.16.1")`. RabbitMQ readiness now accepts
both versions' startup messages.
