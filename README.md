# testcontainers-modules

[![Continuous Integration](https://github.com/testcontainers/testcontainers-rs-modules-community/actions/workflows/ci.yml/badge.svg)](https://github.com/testcontainers/testcontainers-rs-modules-community/actions)
[![crates.io](https://img.shields.io/crates/v/testcontainers-modules.svg)](https://crates.io/crates/testcontainers-modules)
[![Docs.rs](https://docs.rs/testcontainers-modules/badge.svg)](https://docs.rs/testcontainers-modules)

Community maintained modules for [testcontainers]

Provides modules to use for testing components in accordance with [testcontainers-rs].
Every module is treated as a feature inside this crate.

## Usage

1. Depend on [testcontainers-modules] with necessary features (e.g `postgres`, `minio` and etc)
    - Enable `blocking` feature if you want to use modules within synchronous tests (feature-gate for `SyncRunner`)
2. Then start using the modules inside your tests with either `AsyncRunner` or `SyncRunner`

Simple example of using `postgres` module with `SyncRunner` (`blocking` and `postgres` features enabled):

```rust,ignore
use testcontainers_modules::{postgres, testcontainers::runners::SyncRunner};

#[test]
fn test_with_postgres() {
    let container = postgres::Postgres::default().start().unwrap();
    let host_ip = container.get_host().unwrap();
    let host_port = container.get_host_port_ipv4(5432).unwrap();
}
```

**Note**: you don't need to explicitly depend on `testcontainers` as it's re-exported dependency
of `testcontainers-modules` with aligned version between these crates.
For example:

```rust
use testcontainers_modules::testcontainers::ImageExt;
```

You can also see [examples](https://github.com/testcontainers/testcontainers-rs-modules-community/tree/main/examples)
for more details.

### How to override module defaults (version, tag, ENV-variables)

Use the re-exported `ImageExt` trait. Common options return a `ContainerRequest`:

```rust,ignore
use testcontainers_modules::{
    redis::Redis,
    testcontainers::{ContainerRequest, ImageExt}
};


/// Create a Redis module with `6.2-alpine` tag and custom password
fn create_redis() -> ContainerRequest<Redis> {
    Redis::default()
        .with_tag("6.2-alpine")
        .with_env_var("REDIS_PASSWORD", "my_secret_password")
}
```

## Updating from modules 0.15 to 0.16

Modules 0.16 use core 0.29.2 and require Rust 1.89.
See the [migration guide](docs/migration-testcontainers-0.29.md) for dependency
alignment, builder changes, image defaults, and ScyllaDB client connections.

## License

- MIT license ([LICENSE] or <https://opensource.org/license/mit>)

[testcontainers-rs]: https://github.com/testcontainers/testcontainers-rs

[testcontainers]: https://crates.io/crates/testcontainers

[testcontainers-modules]: https://crates.io/crates/testcontainers-modules

[LICENSE]: https://github.com/testcontainers/testcontainers-rs-modules-community/blob/main/LICENSE
