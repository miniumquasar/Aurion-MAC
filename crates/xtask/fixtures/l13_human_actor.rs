use aurion_l1_ledger::audit::{HumanActor, SessionRef, UserId};

pub fn inv_l13_fixture(user_id: UserId, session_ref: SessionRef) -> HumanActor {
    HumanActor::from_session(user_id, session_ref)
}
