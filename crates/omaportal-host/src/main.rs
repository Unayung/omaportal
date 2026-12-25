mod host;

use omaportal_proto::{protocol, quic};

fn main() -> anyhow::Result<()> {
    host::run()
}
