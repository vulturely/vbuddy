use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use uuid::Uuid;
use vulture_chat_crypto::execute_state;

struct Phone {
    state: String,
    account: String,
    binding: Binding,
}
impl Phone {
    fn encrypt(&mut self, clear: &Value, now: i64) -> Vec<u8> {
        let transition = execute_state(
            &self.account,
            json!({"action":"encrypt", "roomId":self.binding.channel,
            "generation":1, "plaintext":clear.to_string()}),
            Some(&self.state),
            (now / 1000) as u64,
        )
        .unwrap();
        self.state = transition.state.unwrap();
        STANDARD
            .decode(transition.output["ciphertext"].as_str().unwrap())
            .unwrap()
    }
}
fn pair(now: i64) -> (Session, Phone) {
    let binding = Binding {
        channel: Uuid::new_v4(),
        family: Uuid::new_v4(),
        device: Uuid::new_v4(),
    };
    let account = format!("fambuddy-parent:{}", Uuid::new_v4());
    let identity = execute_state(
        &account,
        json!({"action":"identity"}),
        None,
        (now / 1000) as u64,
    )
    .unwrap();
    let peer = Peer {
        account_id: account.clone(),
        device_id: identity.output["deviceId"].as_str().unwrap().into(),
        fingerprint: identity.output["fingerprint"].as_str().unwrap().into(),
        key_package: identity.output["keyPackages"][0].as_str().unwrap().into(),
    };
    let enrolled = initialize(binding.clone(), peer.clone(), now).unwrap();
    let joined = execute_state(
        &account,
        json!({"action":"join", "roomId":binding.channel,"generation":1,
        "welcome":enrolled.welcome,"roster":[&enrolled.session.own, &peer]}),
        identity.state.as_deref(),
        (now / 1000) as u64,
    )
    .unwrap();
    (
        enrolled.session,
        Phone {
            state: joined.state.unwrap(),
            account,
            binding,
        },
    )
}
#[test]
fn messages_are_encrypted_and_replay_scope_expiry_tampering_are_rejected() {
    let now = chrono::Utc::now().timestamp_millis();
    let (mut device, mut phone) = pair(now);
    let message = json!({"version":1,"binding":phone.binding,"id":Uuid::new_v4(),"expires_at":now+30_000,
        "payload":{"token":"local-parent-secret","command":{"action":"approve"}}});
    let ciphertext = phone.encrypt(&message, now);
    assert!(!String::from_utf8_lossy(&ciphertext).contains("local-parent-secret"));
    let mut corrupted = ciphertext.clone();
    *corrupted.last_mut().unwrap() ^= 1;
    assert!(receive(&mut device, &corrupted, now).is_err());
    assert_eq!(
        receive(&mut device, &ciphertext, now).unwrap().payload["token"],
        "local-parent-secret"
    );
    assert!(receive(&mut device, &ciphertext, now).is_err());
    let reencrypted = phone.encrypt(&message, now);
    assert!(receive(&mut device, &reencrypted, now).is_err());
    let mut wrong = message.clone();
    wrong["id"] = json!(Uuid::new_v4());
    wrong["binding"]["device"] = json!(Uuid::new_v4());
    assert!(receive(&mut device, &phone.encrypt(&wrong, now), now).is_err());
    let mut expired_message = message.clone();
    expired_message["id"] = json!(Uuid::new_v4());
    expired_message["expires_at"] = json!(now);
    let expired = phone.encrypt(&expired_message, now);
    assert!(receive(&mut device, &expired, now).is_err());
    let persisted = serde_json::to_string(&device).unwrap();
    let mut restarted: Session = serde_json::from_str(&persisted).unwrap();
    assert!(receive(&mut restarted, &ciphertext, now).is_err());
    let answer = send(&mut restarted, json!({"answer":"approved answer"}), now).unwrap();
    let opened = execute_state(
        &phone.account,
        json!({"action":"decrypt", "roomId":phone.binding.channel,
        "generation":1,"ciphertext":STANDARD.encode(answer)}),
        Some(&phone.state),
        (now / 1000) as u64,
    )
    .unwrap();
    assert!(opened.output["plaintext"]
        .as_str()
        .unwrap()
        .contains("approved answer"));
}
