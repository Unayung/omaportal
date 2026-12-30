#[cfg(feature = "iphone")]
compile_error!("The feature is only for omaportal-iphone: --features iphone --bin omaportal-iphone");

mod host;

use omaportal_proto::{local, protocol, quic};

fn main() -> anyhow::Result<()> {
    host::run()
}
