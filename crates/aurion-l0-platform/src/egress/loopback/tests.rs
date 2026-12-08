use std::thread;

use super::*;
use crate::egress::stub::{StubMode, bind, serve};

#[test]
fn a_loopback_request_is_written_and_answered_and_the_hook_runs_between() {
    let listener = bind(0).expect("binds");
    let port = listener.local_addr().expect("address").port();
    let handle = thread::spawn(move || {
        serve(
            &listener,
            StubMode::Valid,
            &std::sync::atomic::AtomicUsize::new(0),
        )
    });
    let mut hooked = false;
    let mut transport = LoopbackTransport::default();
    let answer = transport
        .send(
            "127.0.0.1",
            port,
            br#"{"records":[{"ref":"1"}],"closed_sets":{}}"#,
            &mut || {
                hooked = true;
                Ok(())
            },
        )
        .expect("answered");
    assert!(hooked);
    assert!(String::from_utf8_lossy(&answer).contains("\"ref\":\"1\""));
    drop(handle);
}

#[test]
fn a_non_loopback_address_and_a_dead_port_fail() {
    let mut transport = LoopbackTransport::default();
    assert!(transport.send("10.0.0.1", 9, b"x", &mut || Ok(())).is_err());
    let listener = bind(0).expect("binds");
    let port = listener.local_addr().expect("address").port();
    drop(listener);
    let mut written = false;
    assert!(
        transport
            .send("127.0.0.1", port, b"x", &mut || {
                written = true;
                Ok(())
            })
            .is_err()
    );
    assert!(!written, "nothing was written to a closed port");
}
