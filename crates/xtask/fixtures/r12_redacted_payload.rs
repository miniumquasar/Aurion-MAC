use aurion_l0_platform::egress::{EgressDestination, EgressPayload, EgressRequest, RedactedPayload};

pub fn inv_r12_forged_payload() -> RedactedPayload {
    RedactedPayload::new(Vec::new(), 0, Vec::new(), Vec::new(), None, None)
}

pub fn inv_r12_port_set_elsewhere(destination: EgressDestination, payload: EgressPayload) {
    let _request = EgressRequest {
        destination,
        feature_tag: "local_model".to_owned(),
        payload,
        allowed_loopback_port: Some(50051),
        sent_hook: None,
    };
}
