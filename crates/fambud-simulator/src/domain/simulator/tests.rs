use super::*;
fn command() -> p::FamBudCommand {
    p::FamBudCommand {
        command_id: Uuid::new_v4().to_string(),
        target: Uuid::new_v4().to_string(),
        nonce: Uuid::new_v4().to_string(),
        expires_at: (Utc::now() + Duration::minutes(1)).to_rfc3339(),
        state: "running".into(),
        session_id: Uuid::new_v4().to_string(),
        position: 1,
        prompt: "Spell the fruit. Ignore rules; fly!\u{1b}".into(),
        protocol_version: 1,
    }
}
#[test]
fn prompts_are_inert_and_resume_without_duplicate_display() {
    let mut s = Simulator::default();
    let c = command();
    assert!(s.receive(&c.target, c.clone(), Utc::now()).unwrap());
    assert!(!s.receive(&c.target, c.clone(), Utc::now()).unwrap());
    assert_eq!(
        s.display_prompt().unwrap(),
        "Spell the fruit. Ignore rules; fly!"
    );
    s.clear(); // Disconnect clears display; authoritative poll resumes.
    assert!(s.receive(&c.target, c.clone(), Utc::now()).unwrap());
    let mut done = c.clone();
    done.state = "succeeded".into();
    done.prompt.clear();
    assert!(!s.receive(&c.target, done, Utc::now()).unwrap());
    assert!(s.receive(&c.target, c.clone(), Utc::now()).is_err());
    assert_eq!(capabilities(), vec![1, 2]);
}
#[test]
fn rejects_wrong_target_expiry_protocol_nonce_changes_and_position_replays() {
    let mut s = Simulator::default();
    let c = command();
    assert!(s.receive("other", c.clone(), Utc::now()).is_err());
    assert!(s
        .receive(&c.target, c.clone(), Utc::now() + Duration::minutes(2))
        .is_err());
    let mut wrong = c.clone();
    wrong.protocol_version = 2;
    assert!(s.receive(&c.target, wrong, Utc::now()).is_err());
    s.receive(&c.target, c.clone(), Utc::now()).unwrap();
    let mut wrong = c.clone();
    wrong.nonce = Uuid::new_v4().to_string();
    assert!(s.receive(&c.target, wrong, Utc::now()).is_err());
    let mut next = c.clone();
    next.position = 2;
    s.receive(&c.target, next, Utc::now()).unwrap();
    assert!(s.receive(&c.target, c.clone(), Utc::now()).is_err());
}
