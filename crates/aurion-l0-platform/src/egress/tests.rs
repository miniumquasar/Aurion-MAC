use super::*;

fn payload() -> EgressPayload {
    EgressPayload::Redacted(RedactedPayload::new(
        b"{}".to_vec(),
        1,
        vec![],
        vec!["amount".to_owned()],
        None,
        None,
    ))
}

fn request_to<'a>(
    destination: EgressDestination,
    tag: &str,
    port: Option<u16>,
) -> EgressRequest<'a> {
    EgressRequest {
        destination,
        feature_tag: tag.to_owned(),
        payload: payload(),
        allowed_loopback_port: port,
        sent_hook: None,
    }
}

fn run(
    dir: &Path,
    request: EgressRequest<'_>,
) -> (Result<EgressResponse, EgressFailure>, usize, usize) {
    let mut resolver = MockResolver::default();
    let mut transport = MockTransport::default();
    let result = super::request(dir, request, &mut resolver, &mut transport);
    (result, resolver.calls, transport.calls())
}

#[test]
fn a_fresh_installation_reads_on() {
    let dir = tempfile::tempdir().expect("dir");
    assert_eq!(air_gap_state(dir.path()), AirGap::On);
    assert!(allow_list(dir.path()).entries.is_empty());
}

#[test]
fn a_corrupt_or_unknown_setting_file_reads_on() {
    let dir = tempfile::tempdir().expect("dir");
    set_air_gap(dir.path(), AirGap::Off).expect("set");
    assert_eq!(air_gap_state(dir.path()), AirGap::Off);
    for text in [
        "",
        "off",
        "{\"air_gap\":\"maybe\"}",
        "{\"air_gap\":\"off\",\"x\":1}",
        "\u{0}\u{0}",
    ] {
        fs::write(dir.path().join(AIR_GAP_FILE), text).expect("write");
        assert_eq!(air_gap_state(dir.path()), AirGap::On, "{text:?}");
    }
    fs::remove_file(dir.path().join(AIR_GAP_FILE)).expect("remove");
    assert_eq!(air_gap_state(dir.path()), AirGap::On);
}

#[test]
fn while_on_every_request_is_refused_before_resolution_and_socket() {
    let dir = tempfile::tempdir().expect("dir");
    let remote = EgressDestination::remote("mock-a.test", 443);
    let loopback = EgressDestination::loopback("127.0.0.1", 50051).expect("loopback");
    for (destination, tag, port) in [
        (remote, "cloud_model", None),
        (loopback, LOCAL_MODEL_TAG, Some(50051)),
    ] {
        let (result, resolved, sent) = run(dir.path(), request_to(destination, tag, port));
        let failure = result.expect_err("refused");
        assert_eq!(failure.error, EgressError::AirGapOn);
        assert_eq!(failure.event.kind, EgressEventKind::Refused);
        assert_eq!((resolved, sent), (0, 0));
    }
}

#[test]
fn an_unlisted_or_other_feature_remote_destination_is_refused_before_resolution() {
    let dir = tempfile::tempdir().expect("dir");
    set_air_gap(dir.path(), AirGap::Off).expect("off");
    let a = EgressDestination::remote("mock-a.test", 443);
    let b = EgressDestination::remote("mock-b.test", 443);
    let (empty, resolved, sent) = run(dir.path(), request_to(a.clone(), "cloud_model", None));
    assert_eq!(
        empty.expect_err("empty list").error,
        EgressError::DestinationNotAllowed
    );
    assert_eq!((resolved, sent), (0, 0));
    add_destination(dir.path(), &a, "cloud_model").expect("add");
    for (destination, tag) in [(b, "cloud_model"), (a.clone(), "other_feature")] {
        let (result, resolved, sent) = run(dir.path(), request_to(destination, tag, None));
        assert_eq!(
            result.expect_err("refused").error,
            EgressError::DestinationNotAllowed
        );
        assert_eq!((resolved, sent), (0, 0));
    }
    let (result, resolved, sent) = run(dir.path(), request_to(a, "cloud_model", None));
    let response = result.expect("sent");
    assert_eq!(response.event.kind, EgressEventKind::Sent);
    assert_eq!((resolved, sent), (1, 1));
}

#[test]
fn the_allow_list_holds_remote_destinations_only() {
    let dir = tempfile::tempdir().expect("dir");
    let loopback = EgressDestination::loopback("127.0.0.1", 50051).expect("loopback");
    assert_eq!(
        add_destination(dir.path(), &loopback, "local_model"),
        Err(EgressError::DestinationInvalid)
    );
    assert!(allow_list(dir.path()).entries.is_empty());
    assert_eq!(
        EgressDestination::loopback("10.0.0.1", 1),
        Err(EgressError::DestinationInvalid)
    );
}

#[test]
fn a_loopback_request_needs_the_owner_set_port_and_the_local_model_tag() {
    let dir = tempfile::tempdir().expect("dir");
    set_air_gap(dir.path(), AirGap::Off).expect("off");
    let at = |port| EgressDestination::loopback("127.0.0.1", port).expect("loopback");
    for (destination, tag, allowed) in [
        (at(50051), LOCAL_MODEL_TAG, None),
        (at(50052), LOCAL_MODEL_TAG, Some(50051)),
        (at(50051), "cloud_model", Some(50051)),
    ] {
        let (result, resolved, sent) = run(dir.path(), request_to(destination, tag, allowed));
        assert_eq!(
            result.expect_err("refused").error,
            EgressError::DestinationNotAllowed
        );
        assert_eq!((resolved, sent), (0, 0));
    }
    let (result, resolved, sent) = run(
        dir.path(),
        request_to(at(50051), LOCAL_MODEL_TAG, Some(50051)),
    );
    let response = result.expect("sent");
    assert_eq!(response.event.destination.class, DestinationClass::Loopback);
    assert_eq!(response.event.record_count, 1);
    assert_eq!((resolved, sent), (0, 1));
}

#[test]
fn a_hook_error_closes_the_connection_and_the_event_stays_sent() {
    struct Failing;
    impl SentHook for Failing {
        fn sent(&mut self, _event: &EgressEvent) -> Result<(), String> {
            Err("no".to_owned())
        }
    }
    let dir = tempfile::tempdir().expect("dir");
    set_air_gap(dir.path(), AirGap::Off).expect("off");
    let mut hook = Failing;
    let mut request = request_to(
        EgressDestination::loopback("127.0.0.1", 50051).expect("loopback"),
        LOCAL_MODEL_TAG,
        Some(50051),
    );
    request.sent_hook = Some(&mut hook);
    let mut resolver = MockResolver::default();
    let mut transport = MockTransport::default();
    let failure = super::request(dir.path(), request, &mut resolver, &mut transport)
        .expect_err("hook failed");
    assert_eq!(failure.error, EgressError::TransportFailed);
    assert_eq!(failure.event.kind, EgressEventKind::Sent);
}
