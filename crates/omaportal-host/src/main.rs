mod host;

use omaportal_proto::{local, protocol, quic};

fn main() -> anyhow::Result<()> {
    host::run()
}
