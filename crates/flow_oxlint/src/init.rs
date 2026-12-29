// @lint-ignore-every LICENSELINT
use std::sync::OnceLock;

/// To debug `oxc_resolver`:
/// `OXC_LOG=oxc_resolver oxlint --import-plugin`
///
/// Idempotent and non-panicking if another subscriber was already installed in the same process.
pub fn init_tracing() {
    use tracing_subscriber::filter::Targets;
    use tracing_subscriber::prelude::*;

    static TRACING_INIT: OnceLock<()> = OnceLock::new();
    TRACING_INIT.get_or_init(|| {
        // Usage without the `regex` feature.
        // <https://github.com/tokio-rs/tracing/issues/1436#issuecomment-918528013>
        let targets = std::env::var("OXC_LOG").map_or_else(
            |_| Targets::new(),
            |env_var| {
                use std::str::FromStr;
                Targets::from_str(&env_var).expect("invalid OXC_LOG filter")
            },
        );
        let subscriber = tracing_subscriber::registry()
            .with(targets)
            .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr));
        if let Err(err) = subscriber.try_init() {
            tracing::debug!("tracing subscriber already initialized: {err}");
        }
    });
}
