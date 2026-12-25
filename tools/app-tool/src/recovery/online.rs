//! Trusted PC companion. libcurl owns TLS/DNS; Rust owns admission, encrypted
//! profile handles, bounded files, exact durable mutations and child lifetime.
use super::*;
use base64ct::{Base64, Encoding};
use gen_app_contract::key_portfolio::{AuditPin, Key, State};
use gen_cloud::{
    Login, Purpose, Session,
    lifecycle::{DeviceProposal, EnrollmentTrust, RecoveryTrust},
};
use gen_crypto::{PortableEnvelope, RecipientPublic};
use gen_system::account::{Session as LocalSession, VerifiedAccount};
use serde_json::{Value, json};
use std::{
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Work(PathBuf);
impl Work {
    fn new() -> Result<Self, String> {
        use std::os::unix::fs::DirBuilderExt;
        let mut random = [0; 16];
        gen_crypto::random(&mut random).map_err(err)?;
        let path = std::env::temp_dir().join(format!(
            "ogen-cloud-companion-{}-{}",
            std::process::id(),
            super::super::hex(&random)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| "cloud_private_directory")?;
        Ok(Self(path))
    }
    fn path(&self, name: &str) -> Result<String, String> {
        self.0
            .join(name)
            .to_str()
            .map(str::to_owned)
            .ok_or_else(|| "cloud_path_encoding".into())
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn quote(s: &str) -> Result<String, String> {
    if s.bytes().any(|b| b < 32 || b == 127) {
        return Err("cloud_configuration_invalid".into());
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "cloud_clock_unavailable".into())
}
fn random_id() -> Result<[u8; 32], String> {
    let mut value = [0; 32];
    gen_crypto::random(&mut value).map_err(err)?;
    Ok(value)
}
pub(super) fn decoded(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > 65536 {
        return Err("cloud_reply_capacity".into());
    }
    let mut v: Value = serde_json::from_slice(bytes).map_err(|_| "cloud_reply_invalid")?;
    if v.get("code").is_some_and(|c| c.as_u64() != Some(200))
        || v.get("error").is_some()
        || v.get("errors")
            .is_some_and(|a| a.as_array().is_none_or(|a| !a.is_empty()))
    {
        return Err("cloud_operation_denied".into());
    }
    if let Some(data) = v.get_mut("data") {
        Ok(data.take())
    } else {
        Ok(v)
    }
}
fn json_bytes(value: &Value) -> Result<Zeroizing<Vec<u8>>, String> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|_| "cloud_encoding_invalid".into())
}
pub(super) struct Http {
    pub(super) origin: String,
    root: Zeroizing<Vec<u8>>,
}
impl Http {
    pub(super) fn new(origin: &str, ca: &str) -> Result<Self, String> {
        let authority = origin
            .strip_prefix("https://")
            .ok_or("cloud_https_required")?;
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if origin.len() > 253
            || host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            || port.is_some_and(|p| {
                p.is_empty()
                    || p.starts_with('0')
                    || p.parse::<u16>().ok().is_none_or(|p| p == 0 || p == 443)
            })
        {
            return Err("cloud_origin_invalid".into());
        }
        let root = read(ca, 256 * 1024, false)?;
        if root.is_empty() {
            return Err("cloud_ca_required".into());
        }
        Ok(Self {
            origin: origin.into(),
            root,
        })
    }
    fn request(
        &self,
        path: &str,
        body: Option<&[u8]>,
        session: Option<&Session>,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        self.exchange(path, body, session, None)
    }
    fn exchange(
        &self,
        path: &str,
        body: Option<&[u8]>,
        session: Option<&Session>,
        store_bearer: Option<&str>,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        let store = store_bearer.is_some();
        if let Some(token) = store_bearer
            && (token.len() != 64
                || !token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || !path.starts_with("/publishing/"))
        {
            return Err("store_request_scope_invalid".into());
        }
        if path.len() > 512
            || !path.starts_with('/')
            || path.starts_with("//")
            || !path.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'/' | b'-' | b'_' | b'?' | b'=' | b'&' | b'.')
            })
            || body.is_some_and(|b| b.len() > if store { 3 * 1024 * 1024 } else { 65536 })
        {
            return Err("cloud_request_invalid".into());
        }
        let work = Work::new()?;
        let ca = work.path("ca.pem")?;
        let output = work.path("response")?;
        write_new(&ca, &self.root)?;
        write_new(&output, &[])?;
        let mut config = Zeroizing::new(format!(
            "url = {}\ncacert = {}\noutput = {}\nproto = \"=https\"\nproto-redir = \"=https\"\nproxy = \"\"\nnoproxy = \"*\"\nmax-time = {}\nconnect-timeout = 5\nmax-filesize = 65536\nretry = 0\nsilent\nfail\ntlsv1.3\ntls-max = \"1.3\"\nheader = {}\nheader = \"X-App: {}\"\nheader = \"Content-Type: application/json\"\n",
            quote(&(self.origin.clone() + path))?,
            quote(&ca)?,
            quote(&output)?,
            if store { 125 } else { 15 },
            quote(&format!("Origin: {}", self.origin))?,
            if store {
                "ogen-os-store-v1"
            } else {
                "ogen-os-cloud-v1"
            },
        ));
        if let Some(session) = session {
            let token = session.bearer(now()?, 1).map_err(err)?;
            // Session::bearer produces exactly 64 lowercase hexadecimal bytes.
            // Append directly into the zeroizing configuration; a temporary
            // format!/replace String would leave an unwiped credential copy.
            config.push_str("header = \"Authorization: Bearer ");
            config.push_str(token.as_str());
            config.push_str("\"\n");
        }
        if let Some(token) = store_bearer {
            config.push_str("header = \"Authorization: Bearer ");
            config.push_str(token);
            config.push_str("\"\n");
        }
        if let Some(body) = body {
            let input = work.path("request")?;
            write_new(&input, body)?;
            config.push_str(&format!("data-binary = {}\n", quote(&format!("@{input}"))?));
        }
        let child = Command::new("/usr/bin/curl")
            .args(["--disable", "--config", "-"])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "cloud_curl_unavailable")?;
        let mut child = Process(child);
        child
            .0
            .stdin
            .take()
            .ok_or("cloud_curl_input")?
            .write_all(config.as_bytes())
            .map_err(|_| "cloud_curl_input")?;
        let began = Instant::now();
        loop {
            match child.0.try_wait().map_err(|_| "cloud_curl_wait")? {
                Some(status) => {
                    if !status.success() {
                        return Err("cloud_https_transport_or_admission_failed".into());
                    }
                    break;
                }
                None if began.elapsed() < Duration::from_secs(if store { 127 } else { 17 }) => {
                    thread::sleep(Duration::from_millis(10))
                }
                None => return Err("cloud_https_deadline".into()),
            }
        }
        read(&output, 65536, true)
    }
    pub(super) fn post(
        &self,
        path: &str,
        body: &[u8],
        session: Option<&Session>,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        self.request(path, Some(body), session)
    }
    pub(super) fn post_store(
        &self,
        path: &str,
        body: &[u8],
        token: &str,
    ) -> Result<Zeroizing<Vec<u8>>, String> {
        self.exchange(path, Some(body), None, Some(token))
    }
}
pub(super) fn login(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    address: &str,
    purpose: Purpose,
) -> Result<Session, String> {
    login_to(runtime, http, address, purpose, None)
}
fn login_to(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    address: &str,
    purpose: Purpose,
    expected: Option<gen_system::account::AccountId>,
) -> Result<Session, String> {
    let identity = runtime.cloud_identity().map_err(err)?;
    let login = Login::new(purpose, address, identity.public_key, random_id()?, 1).map_err(err)?;
    let response = http.post(
        "/identity/challenge",
        &login.challenge_request().map_err(err)?,
        None,
    )?;
    let challenge = login
        .challenge(&response, &http.origin, now()?, 1)
        .map_err(err)?;
    let mut signature = runtime
        .sign_cloud_authentication(challenge.message(now()?, 1).map_err(err)?)
        .map_err(err)?;
    let response = http.post(
        "/identity/complete",
        &challenge
            .completion(&mut signature, now()?, 1)
            .map_err(err)?,
        None,
    )?;
    let session = login.session(&response, now()?, 1).map_err(err)?;
    if expected.is_some_and(|account| account != session.account()) {
        return Err("cloud_account_scope_changed".into());
    }
    if let LocalSession::Account(existing) = runtime.session()
        && existing != session.account()
    {
        return Err("cloud_account_scope_changed".into());
    }
    runtime
        .bind_account(
            &mut ApplicationManager::new(),
            VerifiedAccount {
                id: session.account(),
            },
            0,
        )
        .map_err(err)?;
    let receiver = runtime.cloud_receiver().map_err(err)?;
    let identity = runtime.cloud_identity().map_err(err)?;
    let operation = random_id()?;
    let message = gen_cloud::lifecycle::receiving_message(
        &http.origin,
        session.account().0,
        identity.device,
        session.device_epoch(),
        operation,
        &receiver.public,
    )
    .map_err(err)?;
    let mut signature = runtime.sign_cloud_device_approval(&message).map_err(err)?;
    let reply = http.post(
        "/identity/receiving",
        &gen_cloud::lifecycle::receiving_request(
            operation,
            &receiver.public,
            &message,
            &mut signature,
        )
        .map_err(err)?,
        Some(&session),
    )?;
    gen_cloud::lifecycle::receiving_registered(
        &reply,
        identity.device,
        session.device_epoch(),
        gen_crypto::digest(&receiver.public),
    )
    .map_err(err)?;
    Ok(session)
}
fn audit(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
) -> Result<AuditPin, String> {
    let mut pin = runtime.cloud_audit_pin().map_err(err)?;
    for _ in 0..4096 {
        let response = http.request(
            &format!("/wallet/audit?after={}&limit=32", pin.sequence),
            None,
            Some(session),
        )?;
        let next = gen_cloud::wallet::audit_next(&response).map_err(err)?;
        pin = gen_cloud::wallet::audit(&response, pin).map_err(err)?;
        runtime.save_cloud_audit_pin(pin).map_err(err)?;
        if next.is_none() {
            return Ok(pin);
        }
    }
    Err("cloud_audit_archive_required".into())
}
/// Reading an envelope is audited server-side too. Its exact operation remains
/// in the same durable journal until the receipt and audit chain are confirmed.
fn mutation(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
    path: &str,
    operation: [u8; 32],
    body: Zeroizing<Vec<u8>>,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let revision = runtime.cloud_audit_pin().map_err(err)?.revision;
    runtime
        .prepare_cloud_mutation(operation, revision, path, &body)
        .map_err(err)?;
    let response = http.post(path, &body, Some(session))?;
    let accepted = gen_cloud::wallet::mutation_revision(&response, revision).map_err(err)?;
    let receipt = http.request(
        &gen_cloud::wallet::operation_path(operation),
        None,
        Some(session),
    )?;
    if gen_cloud::wallet::operation_result(&receipt, operation, gen_crypto::digest(&body), revision)
        .map_err(err)?
        != Some(accepted)
    {
        return Err("cloud_operation_receipt_mismatch".into());
    }
    audit(runtime, http, session)?;
    import_committed(runtime, path, &body)?;
    runtime
        .confirm_cloud_mutation(operation, gen_crypto::digest(&body), accepted)
        .map_err(err)?;
    Ok(response)
}
fn import_committed(
    runtime: &mut Runtime<FileDisk>,
    path: &str,
    body: &[u8],
) -> Result<(), String> {
    if path != "/wallet/portable" {
        return Ok(());
    }
    let envelope = gen_cloud::wallet::portable::staged(body).map_err(err)?;
    if !runtime.cloud_signer_known(&envelope.signer).map_err(err)? {
        return Err("cloud_portable_signer_not_locally_approved".into());
    }
    runtime
        .import_portable_portfolio_key(&envelope, &envelope.signer)
        .map_err(err)?;
    Ok(())
}
fn retry(runtime: &mut Runtime<FileDisk>, http: &Http, session: &Session) -> Result<(), String> {
    let pending = runtime
        .cloud_pending_mutation()
        .map_err(err)?
        .ok_or("cloud_no_pending_operation")?;
    let reply = http.request(
        &gen_cloud::wallet::operation_path(pending.operation),
        None,
        Some(session),
    )?;
    let revision = match gen_cloud::wallet::operation_result(
        &reply,
        pending.operation,
        pending.body_digest,
        pending.expected_revision,
    )
    .map_err(err)?
    {
        Some(revision) => revision,
        None => gen_cloud::wallet::mutation_revision(
            &http.post(&pending.path, &pending.body, Some(session))?,
            pending.expected_revision,
        )
        .map_err(err)?,
    };
    let receipt = http.request(
        &gen_cloud::wallet::operation_path(pending.operation),
        None,
        Some(session),
    )?;
    if gen_cloud::wallet::operation_result(
        &receipt,
        pending.operation,
        pending.body_digest,
        pending.expected_revision,
    )
    .map_err(err)?
        != Some(revision)
    {
        return Err("cloud_operation_receipt_mismatch".into());
    }
    audit(runtime, http, session)?;
    import_committed(runtime, &pending.path, &pending.body)?;
    runtime
        .confirm_cloud_mutation(pending.operation, pending.body_digest, revision)
        .map_err(err)
}
fn publish_recovery(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
) -> Result<(), String> {
    if let Some(p) = runtime.cloud_recovery_publication().map_err(err)? {
        let body =
            gen_cloud::recovery::publication(&p.kit, &p.message, &p.signature).map_err(err)?;
        let response = http.post("/identity/recovery/install", &body, Some(session))?;
        if !gen_cloud::recovery::publication_result(&response, p.kit_digest).map_err(err)? {
            return Err("cloud_recovery_activation_required".into());
        }
        runtime
            .mark_cloud_recovery_published(p.kit_digest)
            .map_err(err)?;
    }
    Ok(())
}
fn source_signer<'a>(
    envelope: &PortableEnvelope,
    allowed: &'a [Vec<u8>],
) -> Result<&'a [u8], String> {
    allowed
        .iter()
        .find(|public| public.as_slice() == envelope.signer)
        .map(Vec::as_slice)
        .ok_or_else(|| "cloud_portable_signer_not_locally_approved".into())
}
fn device_rows(http: &Http, session: &Session) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    let mut after = None;
    let mut last = None;
    for _ in 0..32 {
        let body = json_bytes(
            &after
                .as_ref()
                .map_or_else(|| json!({}), |id| json!({"after":id})),
        )?;
        let value = decoded(&http.post("/identity/devices/keys", &body, Some(session))?)?;
        let items = value["items"].as_array().ok_or("cloud_devices_invalid")?;
        if items.len() > 2 {
            return Err("cloud_devices_capacity".into());
        }
        for row in items {
            let id = anchor(row["deviceId"].as_str().ok_or("cloud_device_invalid")?)?;
            if last.is_some_and(|last| last >= id) {
                return Err("cloud_device_order_invalid".into());
            }
            last = Some(id);
            result.push(row.clone());
        }
        after = value["next"].as_str().map(str::to_owned);
        if after.is_none() {
            return Ok(result);
        }
        if after.as_deref() != last.map(|id| gen_cloud::hex(&id)).as_deref() {
            return Err("cloud_device_cursor_invalid".into());
        }
    }
    Err("cloud_devices_capacity".into())
}
/// Historical signatures establish who signed an existing encrypted object;
/// they never restore current session/device authority. New writes still pass
/// the server's transaction fences and current account/device epochs.
fn admitted_signers(
    http: &Http,
    session: &Session,
    mut allowed: Vec<Vec<u8>>,
    kit: Option<&RecoveryKit>,
) -> Result<Vec<Vec<u8>>, String> {
    let rows = device_rows(http, session)?;
    for _ in 0..64 {
        let mut added = false;
        for row in &rows {
            let public = Base64::decode_vec(
                row["publicKey"]
                    .as_str()
                    .ok_or("cloud_device_public_invalid")?,
            )
            .map_err(err)?;
            if public.len() != 1952
                || gen_crypto::digest(&public)
                    != anchor(row["deviceId"].as_str().ok_or("cloud_device_invalid")?)?
            {
                return Err("cloud_device_public_invalid".into());
            }
            if allowed.contains(&public) {
                continue;
            }
            let (proof, prefix, new_signature, approving, approval_signature, context) =
                if row["approval"].is_object() {
                    let p = &row["approval"];
                    (
                        p,
                        "OGEN-CLOUD-DEVICE-2\n".to_owned(),
                        "newSignature",
                        Base64::decode_vec(
                            p["approvingPublic"]
                                .as_str()
                                .ok_or("cloud_approval_invalid")?,
                        )
                        .map_err(err)?,
                        "approvalSignature",
                        gen_crypto::CLOUD_DEVICE_CONTEXT,
                    )
                } else if let Some(kit) = kit.filter(|kit| {
                    row["recoveryApproval"]["epoch"].as_u64() == Some(u64::from(kit.epoch))
                }) {
                    (
                        &row["recoveryApproval"],
                        format!("OGEN-CLOUD-RECOVERY-2\n{}\n", http.origin),
                        "deviceSignature",
                        kit.authentication_public.clone(),
                        "recoverySignature",
                        gen_crypto::RECOVERY_PROOF_CONTEXT,
                    )
                } else {
                    continue;
                };
            if !allowed.contains(&approving) {
                continue;
            }
            let message =
                Base64::decode_vec(proof["message"].as_str().ok_or("cloud_approval_invalid")?)
                    .map_err(err)?;
            if message.len() > 2048 || !message.starts_with(prefix.as_bytes()) {
                return Err("cloud_approval_invalid".into());
            }
            let bytes = &message[prefix.len()..];
            let value: Value =
                serde_json::from_slice(bytes).map_err(|_| "cloud_approval_invalid")?;
            if serde_json::to_vec(&value).map_err(|_| "cloud_approval_invalid")? != bytes
                || value["audience"] != http.origin
                || value["accountId"] != gen_cloud::hex(&session.account().0)
                || value["publicKeyDigest"] != row["deviceId"]
                || value["deviceId"] != row["deviceId"]
            {
                return Err("cloud_approval_binding_invalid".into());
            }
            if context == gen_crypto::CLOUD_DEVICE_CONTEXT
                && value["approvingDeviceId"] != gen_cloud::hex(&gen_crypto::digest(&approving))
            {
                return Err("cloud_approval_binding_invalid".into());
            }
            let signature = Base64::decode_vec(
                proof[new_signature]
                    .as_str()
                    .ok_or("cloud_approval_invalid")?,
            )
            .map_err(err)?;
            let approval = Base64::decode_vec(
                proof[approval_signature]
                    .as_str()
                    .ok_or("cloud_approval_invalid")?,
            )
            .map_err(err)?;
            if !gen_crypto::Vault::verify(
                &public,
                &message,
                gen_crypto::CLOUD_DEVICE_CONTEXT,
                &signature,
            )
            .map_err(err)?
                || !gen_crypto::Vault::verify(&approving, &message, context, &approval)
                    .map_err(err)?
            {
                return Err("cloud_approval_signature_invalid".into());
            }
            allowed.push(public);
            added = true;
        }
        if !added {
            break;
        }
    }
    Ok(allowed)
}
fn receive_keys(http: &Http, session: &Session) -> Result<Vec<RecipientPublic>, String> {
    let mut result = Vec::new();
    for item in device_rows(http, session)? {
        if item["active"] != true || item["receivingPublic"].is_null() {
            continue;
        }
        let id = anchor(item["deviceId"].as_str().ok_or("cloud_device_invalid")?)?;
        let public = Base64::decode_vec(
            item["receivingPublic"]
                .as_str()
                .ok_or("cloud_receiver_invalid")?,
        )
        .map_err(err)?;
        if public.len() != 1184 || result.iter().any(|r: &RecipientPublic| r.id == id) {
            return Err("cloud_receiver_invalid".into());
        }
        let version = item["receivingKeyVersion"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|v| *v > 0)
            .ok_or("cloud_receiver_invalid")?;
        result.push(RecipientPublic {
            id,
            key_version: version,
            public,
        });
    }
    Ok(result)
}
fn list(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
) -> Result<Vec<Key>, String> {
    let mut keys = Vec::new();
    let mut after = None;
    audit(runtime, http, session)?;
    for _ in 0..16 {
        let pin = runtime.cloud_audit_pin().map_err(err)?;
        let reply = http.request(&gen_cloud::wallet::list_path(after), None, Some(session))?;
        let p = gen_cloud::wallet::page(&reply, pin.revision).map_err(err)?;
        if p.revision != pin.revision || p.audit_head != pin.hash {
            return Err("cloud_wallet_changed_reload_required".into());
        }
        let gen_app_contract::key_portfolio::Page::Keys(page) = p.page else {
            return Err("cloud_key_page_required".into());
        };
        keys.extend(page.items.into_iter().flatten());
        after = page.next;
        if after.is_none() {
            return Ok(keys);
        }
    }
    Err("cloud_key_capacity".into())
}
fn download(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
    key: &Key,
) -> Result<PortableEnvelope, String> {
    let operation = random_id()?;
    let body = json_bytes(
        &json!({"operationId":gen_cloud::hex(&operation),"expectedRevision":runtime.cloud_audit_pin().map_err(err)?.revision,"keyId":gen_cloud::hex(&key.id),"version":key.version}),
    )?;
    let response = decoded(&mutation(
        runtime,
        http,
        session,
        "/wallet/portable-envelope",
        operation,
        body,
    )?)?;
    let encoded = response["envelope"]
        .as_str()
        .ok_or("cloud_portable_missing")?;
    if encoded.len() > 43692 {
        return Err("cloud_portable_capacity".into());
    }
    let envelope =
        PortableEnvelope::decode(&Base64::decode_vec(encoded).map_err(err)?).map_err(err)?;
    if envelope.descriptor.key != key.id
        || envelope.descriptor.fingerprint != key.fingerprint
        || envelope.descriptor.material_version != u32::from(key.material_version)
        || envelope.envelope_revision != u32::from(key.envelope_revision)
    {
        return Err("cloud_portable_metadata_mismatch".into());
    }
    Ok(envelope)
}
fn upload(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
    key: &Key,
    envelope: &PortableEnvelope,
) -> Result<(), String> {
    let operation = random_id()?;
    let receiver = runtime.cloud_receiver().map_err(err)?;
    let body = json_bytes(
        &json!({"operationId":gen_cloud::hex(&operation),"expectedRevision":runtime.cloud_audit_pin().map_err(err)?.revision,"mode":"rewrap","envelope":Base64::encode_string(&envelope.encode().map_err(err)?),"label":key.label.as_str(),"notBefore":key.not_before,"expiresAt":key.expires_at,"receivingPublic":Base64::encode_string(&receiver.public)}),
    )?;
    mutation(runtime, http, session, "/wallet/portable", operation, body)?;
    Ok(())
}
fn recover_keys(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
    kit: &RecoveryKit,
    secret: &RecoverySecret,
    owner: [u8; 32],
) -> Result<Vec<Key>, String> {
    let identity = runtime.cloud_identity().map_err(err)?;
    let receiver = runtime.cloud_receiver().map_err(err)?;
    let allowed = admitted_signers(
        http,
        session,
        vec![
            kit.owner.clone(),
            kit.authentication_public.clone(),
            identity.public_key,
        ],
        Some(kit),
    )?;
    let mut access = RecoveryAccess::open(kit, secret, owner, &http.origin).map_err(err)?;
    let keys = list(runtime, http, session)?;
    let mut imported = Vec::new();
    for key in keys.iter().filter(|k| k.state == State::Active) {
        let old = download(runtime, http, session, key)?;
        let signer = source_signer(&old, &allowed)?;
        let transferred = access
            .transfer(
                &old,
                signer,
                RecipientPublic {
                    id: identity.device,
                    key_version: 1,
                    public: receiver.public.clone(),
                },
            )
            .map_err(err)?;
        runtime
            .import_portable_portfolio_key(&transferred, &kit.authentication_public)
            .map_err(err)?;
        upload(runtime, http, session, key, &transferred)?;
        imported.push(key.clone());
    }
    Ok(imported)
}
fn enroll_keys(
    runtime: &mut Runtime<FileDisk>,
    http: &Http,
    session: &Session,
    target: &mut Runtime<FileDisk>,
) -> Result<usize, String> {
    let own = runtime.cloud_identity().map_err(err)?;
    let other = target.cloud_identity().map_err(err)?;
    let mut allowed = vec![own.public_key, other.public_key];
    let kit = runtime
        .export_cloud_recovery_kit()
        .ok()
        .map(|b| RecoveryKit::decode(&b))
        .transpose()
        .map_err(err)?;
    if let Some(kit) = &kit {
        allowed.extend([kit.owner.clone(), kit.authentication_public.clone()]);
    }
    let allowed = admitted_signers(http, session, allowed, kit.as_ref())?;
    let device_keys = receive_keys(http, session)?;
    let keys = list(runtime, http, session)?;
    let mut count = 0;
    for key in keys.iter().filter(|k| k.state == State::Active) {
        let old = download(runtime, http, session, key)?;
        let signer = source_signer(&old, &allowed)?;
        let target_receiver = target.cloud_receiver().map_err(err)?;
        if old.recipients.iter().any(|r| {
            r.id == other.device
                && r.key_version == 1
                && r.public_digest == gen_crypto::digest(&target_receiver.public)
        }) {
            target
                .import_portable_portfolio_key(&old, signer)
                .map_err(err)?;
            count += 1;
            continue;
        }
        let mut recipients = Vec::new();
        for old in &old.recipients {
            if let Some(device) = device_keys.iter().find(|d| {
                d.id == old.id
                    && d.key_version == old.key_version
                    && gen_crypto::digest(&d.public) == old.public_digest
            }) {
                recipients.push(RecipientPublic {
                    id: device.id,
                    key_version: device.key_version,
                    public: device.public.clone(),
                });
            } else if let Some(kit) = kit.as_ref().filter(|k| {
                gen_crypto::digest(&k.receiving_public) == old.id && k.epoch == old.key_version
            }) {
                recipients.push(kit.recipient());
            }
        }
        let receiver = target.cloud_receiver().map_err(err)?;
        if !recipients.iter().any(|r| r.id == other.device) {
            recipients.push(RecipientPublic {
                id: other.device,
                key_version: 1,
                public: receiver.public,
            });
        }
        let next = runtime
            .rewrap_portable_portfolio_key(&old, signer, &recipients)
            .map_err(err)?;
        upload(runtime, http, session, key, &next)?;
        runtime
            .import_portable_portfolio_key(&next, &next.signer)
            .map_err(err)?;
        target
            .import_portable_portfolio_key(&next, &next.signer)
            .map_err(err)?;
        count += 1;
    }
    Ok(count)
}
fn recover_profile(args: &[String], password: &mut [u8]) -> Result<(), String> {
    let reopen_password = Zeroizing::new(password.to_vec());
    let mut runtime = unlock(&args[1], password)?;
    let http = Http::new(&args[2], &args[3])?;
    match runtime.cloud_pending_mutation() {
        Ok(Some(_)) => return Err("cloud_pending_requires_explicit_retry".into()),
        Ok(None) | Err(gen_app_contract::AppError::AccountRequired) => {}
        Err(error) => return Err(err(error)),
    }
    let bytes = read(&args[5], gen_crypto::RECOVERY_KIT_LIMIT, false)?;
    let kit = RecoveryKit::decode(&bytes).map_err(err)?;
    let owner = anchor(&args[7])?;
    kit.verify(owner, &http.origin).map_err(err)?;
    let mut code = read(&args[6], 72, true)?;
    let secret = RecoverySecret::parse(&mut code).map_err(err)?;
    let identity = runtime.cloud_identity().map_err(err)?;
    let receiver = runtime.cloud_receiver().map_err(err)?;
    let proposal = DeviceProposal::new(
        identity.public_key,
        receiver.public,
        "Recovered personal profile",
        random_id()?,
    )
    .map_err(err)?;
    let response = http.post(
        "/identity/recovery/challenge",
        &proposal.recovery_request(&args[4]).map_err(err)?,
        None,
    )?;
    let challenge = proposal
        .recovery_challenge(
            &response,
            RecoveryTrust {
                audience: &http.origin,
                account: kit.account,
                owner_anchor: owner,
                kit_digest: kit.digest().map_err(err)?,
                now: now()?,
                epoch: 1,
            },
        )
        .map_err(err)?;
    let mut signature = runtime
        .sign_cloud_device_approval(challenge.message(now()?, 1).map_err(err)?)
        .map_err(err)?;
    let body = challenge
        .completion(&secret, &mut signature, now()?, 1)
        .map_err(err)?;
    let result = decoded(&http.post("/identity/recovery/complete", &body, None)?)?;
    if result["accountId"] != gen_cloud::hex(&kit.account)
        || result["deviceId"] != gen_cloud::hex(&proposal.device)
        || result["registered"] != true
        || result["loginRequired"] != true
    {
        return Err("cloud_recovery_admission_mismatch".into());
    }
    let session = login_to(
        &mut runtime,
        &http,
        &args[4],
        Purpose::Login,
        Some(gen_system::account::AccountId(kit.account)),
    )?;
    if session.account().0 != kit.account {
        return Err("cloud_recovery_account_mismatch".into());
    }
    runtime
        .adopt_cloud_recovery_kit(&bytes, owner, &http.origin)
        .map_err(err)?;
    let pin = runtime.cloud_audit_pin().map_err(err)?;
    if pin.sequence == 0 && kit.checkpoint.sequence > 0 {
        runtime.save_cloud_audit_pin(kit.checkpoint).map_err(err)?;
    }
    let imported = recover_keys(&mut runtime, &http, &session, &kit, &secret, owner)?;
    http.post("/identity/logout", b"{}", Some(&session))?;
    drop(runtime.into_device());
    let mut reopen_password = Zeroizing::new(reopen_password.to_vec());
    let mut remounted = unlock(&args[1], &mut reopen_password)?;
    for key in &imported {
        let actual = remounted
            .verify_portable_portfolio_key(key.id, key.material_version, key.algorithm)
            .map_err(err)?;
        if actual != key.fingerprint {
            return Err("cloud_independent_remount_mismatch".into());
        }
    }
    println!(
        "{}",
        json!({
            "cloud_recovery_admitted": true, "portable_keys_restored": imported.len(),
            "independent_remount_verified": true, "raw_keys_exported": false,
        })
    );
    Ok(())
}
fn enroll_profile(args: &[String], password: &mut [u8]) -> Result<(), String> {
    let mut owner = unlock(&args[1], password)?;
    let mut target_password = read(&args[6], 128, true)?;
    if target_password.len() < 12 {
        return Err("cloud_target_password_invalid".into());
    }
    let mut target = unlock(&args[2], &mut target_password)?;
    let http = Http::new(&args[3], &args[4])?;
    let session = login(&mut owner, &http, &args[5], Purpose::Login)?;
    if owner.cloud_pending_mutation().map_err(err)?.is_some() {
        return Err("cloud_pending_requires_explicit_retry".into());
    }
    let identity = target.cloud_identity().map_err(err)?;
    let receiver = target.cloud_receiver().map_err(err)?;
    let proposal = DeviceProposal::new(
        identity.public_key,
        receiver.public,
        "Approved personal profile",
        random_id()?,
    )
    .map_err(err)?;
    let owner_id = owner.cloud_identity().map_err(err)?.device;
    if args[0] != "cloud-enroll-resume" {
        let reply = http.post(
            "/identity/enrollment/challenge",
            &proposal.enrollment_request().map_err(err)?,
            Some(&session),
        )?;
        let challenge = proposal
            .enrollment_challenge(
                &reply,
                EnrollmentTrust {
                    audience: &http.origin,
                    account: session.account().0,
                    approver: owner_id,
                    now: now()?,
                    epoch: 1,
                },
            )
            .map_err(err)?;
        let message = challenge.message(now()?, 1).map_err(err)?;
        let mut candidate_signature = target.sign_cloud_device_approval(message).map_err(err)?;
        let mut approval = owner.sign_cloud_device_approval(message).map_err(err)?;
        let body = challenge
            .completion(&mut candidate_signature, &mut approval, now()?, 1)
            .map_err(err)?;
        let result =
            decoded(&http.post("/identity/enrollment/complete", &body, Some(&session))?)?;
        if result["deviceId"] != gen_cloud::hex(&proposal.device) {
            return Err("cloud_enrollment_admission_mismatch".into());
        }
    }
    let target_session = login_to(
        &mut target,
        &http,
        &args[5],
        Purpose::Login,
        Some(session.account()),
    )?;
    if target_session.account() != session.account() {
        return Err("cloud_target_account_mismatch".into());
    }
    let count = enroll_keys(&mut owner, &http, &session, &mut target)?;
    audit(&mut target, &http, &target_session)?;
    http.post("/identity/logout", b"{}", Some(&session))?;
    http.post("/identity/logout", b"{}", Some(&target_session))?;
    println!(
        "{}",
        json!({
            "device_approved": true, "portable_keys_transferred": count, "raw_keys_exported": false,
        })
    );
    Ok(())
}
pub(super) fn run(args: &[String]) -> Result<(), String> {
    let mut password = super::super::password()?;
    match args.first().map(String::as_str) {
        Some("cloud-sign-in") if args.len() == 6 => {
            let mut runtime = unlock(&args[1], &mut password)?;
            let http = Http::new(&args[2], &args[3])?;
            let purpose = match args[5].as_str() {
                "register" => Purpose::Register,
                "login" => Purpose::Login,
                _ => return Err("cloud_purpose_invalid".into()),
            };
            let session = login(&mut runtime, &http, &args[4], purpose)?;
            publish_recovery(&mut runtime, &http, &session)?;
            audit(&mut runtime, &http, &session)?;
            http.post("/identity/logout", b"{}", Some(&session))?;
            println!("{}", json!({"cloud_authenticated": true, "recovery_publication_checked": true}));
            Ok(())
        }
        Some("cloud-key-create") if args.len() == 6 => {
            let mut runtime = unlock(&args[1], &mut password)?;
            let http = Http::new(&args[2], &args[3])?;
            let algorithm = match args[5].as_str() {
                "mlkem" => gen_app_contract::key_portfolio::Algorithm::MlKem768,
                "mldsa" => gen_app_contract::key_portfolio::Algorithm::MlDsa65,
                "xgen" => gen_app_contract::key_portfolio::Algorithm::XgenK512,
                _ => return Err("cloud_algorithm_invalid".into()),
            };
            let session = login(&mut runtime, &http, &args[4], Purpose::Login)?;
            publish_recovery(&mut runtime, &http, &session)?;
            let pin = audit(&mut runtime, &http, &session)?;
            if runtime.cloud_pending_mutation().map_err(err)?.is_some() {
                return Err("cloud_pending_requires_explicit_retry".into());
            }
            let envelope = runtime.create_portable_portfolio_key(random_id()?, 1, algorithm).map_err(err)?;
            let receiver = runtime.cloud_receiver().map_err(err)?;
            let operation = random_id()?;
            let body = gen_cloud::wallet::portable_put(
                operation, pin.revision, "create", &envelope, &receiver.public,
            ).map_err(err)?;
            mutation(&mut runtime, &http, &session, "/wallet/portable", operation, body)?;
            http.post("/identity/logout", b"{}", Some(&session))?;
            println!("{}", json!({"portable_key_created": true, "raw_keys_exported": false}));
            Ok(())
        }
        Some("cloud-retry") if args.len() == 5 => {
            let mut runtime = unlock(&args[1], &mut password)?;
            let http = Http::new(&args[2], &args[3])?;
            let session = login(&mut runtime, &http, &args[4], Purpose::Login)?;
            retry(&mut runtime, &http, &session)?;
            http.post("/identity/logout", b"{}", Some(&session))?;
            println!("{}", json!({"exact_operation_resolved": true}));
            Ok(())
        }
        Some("cloud-recover") if args.len() == 8 => recover_profile(args, &mut password),
        Some("cloud-enroll"|"cloud-enroll-resume") if args.len() == 7 => enroll_profile(args, &mut password),
        _ => Err(concat!(
            "usage: cloud-sign-in <closed-image> <https-origin> <CA-file> <address> <register|login> | ",
            "cloud-key-create <closed-image> <https-origin> <CA-file> <address> <mlkem|mldsa|xgen> | ",
            "cloud-retry <closed-image> <https-origin> <CA-file> <address> | ",
            "cloud-recover <closed-image> <https-origin> <CA-file> <address> <kit-file> <secret-file> <owner-anchor> | ",
            "cloud-enroll <owner-image> <target-image> <https-origin> <CA-file> <address> <target-password-0600-file>; ",
            "owner/profile password on stdin",
        ).into()),
    }
}
