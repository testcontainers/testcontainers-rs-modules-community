#![cfg(any(feature = "anvil", feature = "dex", feature = "valkey"))]

use testcontainers_modules::testcontainers::{core::ImageSelection, ImageExt};

#[cfg(feature = "anvil")]
#[test]
fn anvil_options_survive_selection_and_network_overrides() {
    use testcontainers_modules::anvil::AnvilNode;

    let request = AnvilNode::latest()
        .with_tag_and_digest("nightly", "sha256:example")
        .with_network(("backend", ["anvil"]))
        .configure_image(|image| image.with_chain_id(31337).with_fork_block_number(123));

    assert_eq!(
        request.image_reference().selection(),
        &ImageSelection::TagAndDigest {
            tag: "nightly".into(),
            digest: "sha256:example".into(),
        }
    );
    let command: Vec<_> = request.cmd().map(|arg| arg.into_owned()).collect();
    assert!(command
        .windows(2)
        .any(|args| args == ["--chain-id", "31337"]));
    assert!(command
        .windows(2)
        .any(|args| args == ["--fork-block-number", "123"]));
    assert_eq!(request.networks()[0].aliases(), &["anvil"]);
}

#[cfg(feature = "dex")]
#[test]
fn dex_uses_shared_selection_builders() {
    use testcontainers_modules::dex::Dex;

    let request = Dex::default()
        .with_tag("v2.42.0")
        .configure_image(|image| image.with_simple_user().with_simple_client())
        .with_digest("sha256:example");

    assert_eq!(
        request.image_reference().selection(),
        &ImageSelection::Digest("sha256:example".into())
    );
}

#[cfg(feature = "valkey")]
#[test]
fn valkey_latest_retains_configuration_after_selection_override() {
    use testcontainers_modules::valkey::Valkey;

    let request = Valkey::latest()
        .configure_image(|image| {
            image
                .with_valkey_extra_flags("--maxmemory 2mb")
                .with_valkey_conf(b"maxmemory 2mb")
        })
        .with_tag("8.0.2-alpine");

    assert_eq!(
        request.image_reference().selection(),
        &ImageSelection::Tag("8.0.2-alpine".into())
    );
    assert!(request
        .env_vars()
        .any(|(key, value)| key == "VALKEY_EXTRA_FLAGS" && value == "--maxmemory 2mb"));
    assert_eq!(request.copy_to_sources().count(), 1);
}
