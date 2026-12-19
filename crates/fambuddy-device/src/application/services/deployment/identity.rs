//! Muted household initialization and least-privilege TLS/private identity files.
use super::configuration::{app_origin, relay_origin};
use crate::{
    application::ports::deployment::{DeploymentHost, DeploymentRepository},
    domain::deployment::*,
    Result,
};
use std::collections::BTreeMap;

pub fn initialize<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    options: &ProvisionOptions,
    accounts: &[Account; 3],
) -> Result<()> {
    let root = &repository.paths().root;
    let root_account = host.account("root")?;
    let [hub, agent, capture] = accounts;
    let key = root.join("hub/database.key");
    repository.private_file(&PrivateFile {
        path: key.clone(),
        body: host.random_key()?.to_vec(),
        owner: *hub,
        mode: 0o600,
    })?;
    let mut environment = BTreeMap::from([
        (
            "FAMBUDDY_DATABASE".to_owned(),
            "/var/lib/fambuddy/hub/home.db".to_owned(),
        ),
        (
            "FAMBUDDY_DATABASE_KEY_FILE".into(),
            key.to_string_lossy().into_owned(),
        ),
        (
            "FAMBUDDY_TLS_CERT".into(),
            root.join("hub/server.crt").to_string_lossy().into_owned(),
        ),
        (
            "FAMBUDDY_TLS_KEY".into(),
            root.join("hub/server.key").to_string_lossy().into_owned(),
        ),
        (
            "FAMBUDDY_APP_ORIGINS".into(),
            app_origin(&options.app_origin)?,
        ),
        ("FAMBUDDY_LISTEN".into(), "0.0.0.0:5443".into()),
    ]);
    if let Some(origin) = &options.media.relay_origin {
        environment.insert("FAMBUDDY_RELAY_ORIGIN".into(), relay_origin(origin)?);
    }
    let turn_urls = options.media.turn_urls.clone().unwrap_or_default();
    if !turn_urls.is_empty() {
        environment.insert("FAMBUDDY_TURN_URLS".into(), turn_urls.join(","));
    }
    // The hub refuses voice, screen and camera commands on a Sibling; a Buddy writes no
    // role, as before roles existed.
    let sibling = options.role == Some(Role::Sibling);
    if sibling {
        environment.insert(ROLE_VARIABLE.into(), Role::Sibling.name().into());
    }
    repository.private_file(&PrivateFile {
        path: root.join("hub.env"),
        body: environment
            .iter()
            .map(|(key, value)| format!("{key}={value}\n"))
            .collect::<String>()
            .into_bytes(),
        owner: root_account,
        mode: 0o600,
    })?;
    let mut command = CommandSpec::new("runuser")
        .arg("-u")
        .arg("fambuddy-hub")
        .arg("--")
        .arg("env");
    for (key, value) in environment {
        command = command.arg(format!("{key}={value}"));
    }
    command = command
        .arg(
            repository
                .paths()
                .application
                .join("bin/fambuddy-hub")
                .to_string_lossy(),
        )
        .arg("init");
    let identity: serde_json::Value = serde_json::from_slice(&host.run(&command)?.stdout)?;
    let credential = identity["credential"]
        .as_str()
        .ok_or("Hub did not return a device credential")?;
    if credential.is_empty() {
        return Err("Hub returned an empty credential".into());
    }
    repository.private_file(&PrivateFile {
        path: root.join("agent/device.token"),
        body: credential.as_bytes().to_vec(),
        owner: *agent,
        mode: 0o600,
    })?;
    repository.private_file(&PrivateFile {
        path: root.join("device.json"),
        body: serde_json::to_vec(
            &serde_json::json!({"family":identity["family"],"device":identity["device"]}),
        )?,
        owner: root_account,
        mode: 0o600,
    })?;
    let mut config = serde_json::json!({"gateway":"https://127.0.0.1:5443","ca":root.join("ca.crt"),"credential_file":root.join("agent/device.token"),"capture_uid":capture.uid,"socket":"/run/fambuddy/capture.sock","indicator_file":"/run/fambuddy/state","speaker":DEFAULT_SPEAKER,"webrtc":true,"voice_feedback":true,"display_enabled":false,"turn_urls":turn_urls,"voice_model":"/opt/fambuddy/models/en_US-ljspeech-medium.onnx"});
    if let Some(settings) = &options.hardware {
        let object = config
            .as_object_mut()
            .ok_or("Invalid agent configuration")?;
        crate::domain::hardware::apply_agent(object, settings);
    }
    if let Some(settings) = options.hardware.as_ref().filter(|_| !sibling) {
        // The capture service's devices, ready for when a parent enables listening;
        // nothing here starts capture.
        let mut capture_settings = serde_json::json!({"socket":"/run/fambuddy/capture.sock","indicator_file":"/run/fambuddy/state","capture_uid":capture.uid});
        crate::domain::hardware::apply_capture(
            capture_settings
                .as_object_mut()
                .ok_or("Invalid capture configuration")?,
            settings,
        );
        repository.private_file(&PrivateFile {
            path: root.join("capture.json"),
            body: serde_json::to_vec(&capture_settings)?,
            owner: *capture,
            mode: 0o600,
        })?;
    }
    repository.private_file(&PrivateFile {
        path: root.join("agent.json"),
        body: serde_json::to_vec(&config)?,
        owner: *agent,
        mode: 0o600,
    })?;
    Ok(())
}
pub fn tls<R: DeploymentRepository, H: DeploymentHost>(
    repository: &R,
    host: &H,
    hostname: &str,
    address: &str,
) -> Result<()> {
    let root = &repository.paths().root;
    let authority = root.join("authority.key");
    let ca = root.join("ca.crt");
    let key = root.join("hub/server.key");
    let cert = root.join("hub/server.crt");
    let csr = root.join("hub/server.csr");
    let ext = root.join("hub/server.ext");
    host.run(
        &CommandSpec::new("openssl")
            .arg("req")
            .arg("-x509")
            .arg("-newkey")
            .arg("rsa:3072")
            .arg("-nodes")
            .arg("-days")
            .arg("365")
            .arg("-subj")
            .arg("/CN=FamBuddy Home CA")
            .arg("-keyout")
            .arg(authority.to_string_lossy())
            .arg("-out")
            .arg(ca.to_string_lossy())
            .arg("-addext")
            .arg("basicConstraints=critical,CA:TRUE")
            .arg("-addext")
            .arg("keyUsage=critical,keyCertSign,cRLSign"),
    )?;
    host.run(
        &CommandSpec::new("openssl")
            .arg("req")
            .arg("-new")
            .arg("-newkey")
            .arg("rsa:3072")
            .arg("-nodes")
            .arg("-subj")
            .arg("/CN=FamBuddy")
            .arg("-keyout")
            .arg(key.to_string_lossy())
            .arg("-out")
            .arg(csr.to_string_lossy()),
    )?;
    repository.private_file(&PrivateFile{path:ext.clone(),body:format!("subjectAltName=DNS:{hostname},DNS:localhost,IP:127.0.0.1,IP:{address}\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\n").into_bytes(),owner:host.account("root")?,mode:0o600})?;
    host.run(
        &CommandSpec::new("openssl")
            .arg("x509")
            .arg("-req")
            .arg("-in")
            .arg(csr.to_string_lossy())
            .arg("-CA")
            .arg(ca.to_string_lossy())
            .arg("-CAkey")
            .arg(authority.to_string_lossy())
            .arg("-CAcreateserial")
            .arg("-days")
            .arg("90")
            .arg("-extfile")
            .arg(ext.to_string_lossy())
            .arg("-out")
            .arg(cert.to_string_lossy()),
    )?;
    repository.finalize_tls(host.account("fambuddy-hub")?)
}
