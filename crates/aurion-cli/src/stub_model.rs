//! `aurion-cli stub-model <port> <mode>`: the stub local model process of the S39 gate. The
//! listener lives in `aurion-l0-platform::egress::stub`; this only starts it.

use std::io::Write;

use aurion_l0_platform::egress::stub::{StubMode, bind, serve};

/// Serves on 127.0.0.1:`port` until killed (or, in mode `die`, until the first request is read).
pub fn run(port: &str, mode: &str, stderr: &mut dyn Write) -> u8 {
    let (Ok(port), Some(mode)) = (port.parse::<u16>(), StubMode::parse(mode)) else {
        let _ = writeln!(
            stderr,
            "usage: aurion-cli stub-model <port> <valid|unknown-id|amount-field|confidence-field|die>"
        );
        return 2;
    };
    match bind(port) {
        Ok(listener) => {
            serve(&listener, mode, &std::sync::atomic::AtomicUsize::new(0));
            0
        }
        Err(cause) => {
            let _ = writeln!(stderr, "{cause}");
            2
        }
    }
}
