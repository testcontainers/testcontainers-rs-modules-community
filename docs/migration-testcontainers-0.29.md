# Migrating to testcontainers 0.29

This update moves all community modules from core 0.28 to the API planned for
core 0.29. Use Rust **1.89 or newer** in development and CI.

## Dependency alignment

Use `testcontainers_modules::testcontainers` for core types and traits. If you
also depend on core directly, select the same source and revision as this crate;
a crates.io dependency and a git dependency are distinct crates even when their
version numbers match.

While core 0.29 is unreleased, both normal and development dependencies are
pinned to `2b83b429cf4e74e9e85aabf88ed26052cf6f0606` in the core repository.
Before releasing modules, replace both git dependencies with crates.io
`testcontainers = "0.29"`, retaining their feature settings.

For the complete core API and behavior changes, see the
[0.28 to 0.29 migration guide](https://github.com/testcontainers/testcontainers-rs/blob/main/docs/migration/0.28-to-0.29.md).

## Module builders and image selection

Default image names and tags are retained. All modules implement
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
