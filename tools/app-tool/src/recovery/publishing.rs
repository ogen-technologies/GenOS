//! Explicit existing-package publication companion. The native Cloud session
//! never leaves this process; only an expiring Store grant is exported privately.
use super::online::{Http, decoded, login};
use super::*;
use base64ct::{Base64, Encoding};
use gen_app_contract::authoring::ports::{ProjectRevision, PublicationReceipt};
use gen_cloud::{
    Purpose,
    publishing::{self, GrantToken, Operation, PublisherKey},
};
use gen_store::authoring::{Publication, ValidatedArtifact};
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroize;

pub(super) fn handles(args: &[String]) -> bool {
    args.first().is_some_and(|s| {
        matches!(
            s.as_str(),
            "cloud-publisher-enroll"
                | "cloud-publisher-grant"
                | "cloud-publisher-revoke"
                | "store-review"
                | "store-validate"
                | "store-enroll"
                | "store-publish"
                | "store-reconcile"
                | "store-withdraw"
        )
    })
}
fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|t| t.as_secs())
        .map_err(|_| "publishing_clock_unavailable".into())
}
fn random() -> Result<[u8; 32], String> {
    let mut id = [0; 32];
    gen_crypto::random(&mut id).map_err(err)?;
    Ok(id)
}
fn number(value: &Value, name: &str) -> Result<u64, String> {
    value
        .get(name)
        .and_then(Value::as_u64)
        .ok_or_else(|| "publishing_response_invalid".into())
}
fn text<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| "publishing_response_invalid".into())
}
fn encode(value: &Value) -> Result<Zeroizing<Vec<u8>>, String> {
    publishing::encode(value).map_err(err)
}
fn print_receipt(receipt: PublicationReceipt) {
    println!(
        "{}",
        json!({"family":gen_cloud::hex(&receipt.family),"artifact":gen_cloud::hex(&receipt.artifact),"setDigest":gen_cloud::hex(&receipt.set_digest),"revision":receipt.review_revision,"state":format!("{:?}",receipt.state)})
    );
}
fn publisher(args: &[String], issue: bool) -> Result<(), String> {
    let mut password = super::super::password()?;
    let mut runtime = unlock(&args[1], &mut password)?;
    let http = Http::new(&args[2], &args[3])?;
    let session = login(&mut runtime, &http, &args[4], Purpose::Login)?;
    let key_id = anchor(&args[6])?;
    let key_version = args[7]
        .parse::<u16>()
        .map_err(|_| "publishing_key_version")?;
    let public = match runtime.publisher_public_key(key_id, key_version) {
        Ok(public) => public,
        Err(gen_app_contract::AppError::NotFound) => {
            let envelope = runtime
                .local_portable_portfolio_key(key_id, key_version)
                .map_err(err)?;
            if !runtime.cloud_signer_known(&envelope.signer).map_err(err)? {
                return Err("publishing_local_signer_not_admitted".into());
            }
            runtime
                .import_portable_portfolio_key(&envelope, &envelope.signer)
                .map_err(err)?;
            runtime
                .publisher_public_key(key_id, key_version)
                .map_err(err)?
        }
        Err(error) => return Err(err(error)),
    };
    let key = PublisherKey {
        account: session.account().0,
        device: session.device(),
        key_id,
        key_version,
        public,
        label: gen_app_contract::Text::new(&args[8]).map_err(err)?,
        operation: random()?,
    };
    let response = http.post(
        "/publishing/key/challenge",
        &key.request().map_err(err)?,
        Some(&session),
    )?;
    let challenge = key.challenge(&response, &args[5], now()?).map_err(err)?;
    let mut signature = runtime
        .sign_publisher_proof(challenge.proof(), now()?)
        .map_err(err)?;
    let result = decoded(&http.post(
        "/publishing/key/complete",
        &challenge.complete(&mut signature, now()?).map_err(err)?,
        Some(&session),
    )?)?;
    if text(&result, "publisher")? != gen_cloud::hex(&gen_crypto::digest(&key.public))
        || number(&result, "keyVersion")? != u64::from(key_version)
    {
        return Err("publishing_key_binding_changed".into());
    }
    if !issue {
        http.post("/identity/logout", b"{}", Some(&session))?;
        println!(
            "{}",
            json!({"publisher":gen_cloud::hex(&gen_crypto::digest(&key.public)),"key_proved":true,"store_approval_required":true})
        );
        return Ok(());
    }
    let token = GrantToken::new(random()?).map_err(err)?;
    let expires = now()?.saturating_add(600).min(session.expires_at());
    let body = publishing::grant_request(
        &token,
        gen_crypto::digest(&key.public),
        key_version,
        expires,
        &Operation::ALL,
    )
    .map_err(err)?;
    let response = http.post("/publishing/grant", &body, Some(&session))?;
    let grant = publishing::Grant::parse(&response, &token, &args[5], &key, now()?).map_err(err)?;
    let instant = now()?;
    if Operation::ALL.iter().any(|op| !grant.permits(*op, instant)) {
        return Err("publishing_grant_scope_invalid".into());
    }
    let metadata = json!({"schema":"ogen.store.private-grant.v1","grantId":gen_cloud::hex(&grant.reference.grant),"epoch":grant.reference.epoch,"publisher":gen_cloud::hex(&grant.reference.publisher),"keyVersion":grant.reference.key_version,"account":gen_cloud::hex(&grant.account),"audience":args[5],"expiresAt":grant.expires});
    let mut file = encode(&metadata)?;
    if file.pop() != Some(b'}') {
        return Err("publishing_encoding".into());
    }
    file.extend_from_slice(b",\"token\":\"");
    let bearer = token.bearer();
    file.extend_from_slice(bearer.as_bytes());
    file.extend_from_slice(b"\"}");
    write_new(&args[9], &file)?;
    // Logging out here would revoke the derived grant. The source session is
    // intentionally retained server-side until expiry; its secret is dropped.
    println!(
        "{}",
        json!({"grantId":gen_cloud::hex(&grant.reference.grant),"expiresAt":grant.expires,"private_grant_written":true,"cloud_session_exported":false})
    );
    Ok(())
}
struct PrivateGrant {
    token: GrantToken,
    publisher: [u8; 32],
    grant: [u8; 32],
    epoch: u64,
    audience: String,
    expires: u64,
}
impl PrivateGrant {
    fn read(path: &str) -> Result<Self, String> {
        let bytes = read(path, 4096, true)?;
        let mut value: Value =
            serde_json::from_slice(&bytes).map_err(|_| "publishing_grant_file_invalid")?;
        if text(&value, "schema")? != "ogen.store.private-grant.v1" {
            return Err("publishing_grant_file_invalid".into());
        }
        let token = GrantToken::from_hex(text(&value, "token")?).map_err(err)?;
        if let Some(Value::String(mut secret)) = value.get_mut("token").map(Value::take) {
            secret.zeroize();
        }
        let grant = anchor(text(&value, "grantId")?)?;
        if grant != token.id() {
            return Err("publishing_grant_file_binding".into());
        }
        Ok(Self {
            token,
            publisher: anchor(text(&value, "publisher")?)?,
            grant,
            epoch: number(&value, "epoch")?,
            audience: text(&value, "audience")?.into(),
            expires: number(&value, "expiresAt")?,
        })
    }
    fn post(&self, http: &Http, path: &str, body: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        if self.audience != http.origin || self.expires <= now()? {
            return Err("publishing_grant_expired_or_foreign".into());
        }
        let token = self.token.bearer();
        http.post_store(path, body, token.as_str())
    }
}
struct Prepared {
    publication: Publication,
    bytes: Vec<Zeroizing<Vec<u8>>>,
}
fn prepare(paths: &[String]) -> Result<Prepared, String> {
    if paths.is_empty() || paths.len() > 2 {
        return Err("publishing_one_or_two_packages".into());
    }
    let mut bytes = Vec::new();
    for path in paths {
        bytes.push(read(path, gen_app_contract::PACKAGE_LIMIT, false)?);
    }
    let parts = gen_package::PackageParts::parse(&bytes[0]).map_err(err)?;
    let project = if let Some(program) = parts.program {
        let program = gen_studio::compile::Program::decode(program).map_err(err)?;
        let document = program.project();
        let source = gen_studio::codec::encode(document).map_err(err)?;
        ProjectRevision {
            project: document.id,
            revision: document.revision,
            source_digest: gen_crypto::digest(&source),
        }
    } else {
        let app = gen_package::application_id(
            gen_crypto::digest(parts.public),
            parts.manifest.bundle.as_str(),
        );
        let mut names: Vec<String> = bytes
            .iter()
            .map(|b| gen_cloud::hex(&gen_crypto::digest(b)))
            .collect();
        names.sort();
        ProjectRevision {
            project: app.0,
            source_digest: gen_crypto::digest(&serde_json::to_vec(&names).map_err(err)?),
            revision: parts.manifest.version,
        }
    };
    let first = ValidatedArtifact::inspect(project, &bytes[0]).map_err(err)?;
    let second = bytes
        .get(1)
        .map(|b| ValidatedArtifact::inspect(project, b))
        .transpose()
        .map_err(err)?;
    Ok(Prepared {
        publication: Publication::new(first, second).map_err(err)?,
        bytes,
    })
}
fn review(paths: &[String]) -> Result<(), String> {
    let Prepared { publication, .. } = prepare(paths)?;
    println!(
        "{}",
        json!({"application":gen_cloud::hex(&publication.first().application.0),"publisher":gen_cloud::hex(&publication.first().publisher),"version":publication.first().version,"project":gen_cloud::hex(&publication.first().project.project),"projectRevision":publication.first().project.revision,"sourceDigest":gen_cloud::hex(&publication.first().project.source_digest),"artifacts":publication.artifacts().map(|a|json!({"artifact":gen_cloud::hex(&a.artifact),"architecture":format!("{:?}",a.architecture),"bytes":a.bytes})).collect::<Vec<_>>(),"confirmation":gen_cloud::hex(&publication.set_digest()),"build_provided":false})
    );
    Ok(())
}
fn validate(args: &[String]) -> Result<(), String> {
    let http = Http::new(&args[1], &args[2])?;
    let grant = PrivateGrant::read(&args[3])?;
    let Prepared { publication, bytes } = prepare(&args[4..])?;
    let fact = publication.first();
    if fact.publisher != grant.publisher {
        return Err("publishing_package_publisher_changed".into());
    }
    let result = decoded(&grant.post(
        &http,
        "/publishing/validate",
        &encode(&json!({"package":Base64::encode_string(&bytes[0])}))?,
    )?)?;
    if text(&result, "artifact")? != gen_cloud::hex(&fact.artifact)
        || text(&result, "manifestDigest")? != gen_cloud::hex(&fact.manifest_digest)
        || text(&result, "publisher")? != gen_cloud::hex(&fact.publisher)
    {
        return Err("publishing_validation_changed".into());
    }
    println!(
        "{}",
        json!({"artifact":gen_cloud::hex(&fact.artifact),"signature_valid":true,"server_contract_valid":true,"published":false})
    );
    Ok(())
}
fn journal(
    publication: &Publication,
    origin: &str,
    operations: &[[u8; 32]],
    submit: [u8; 32],
) -> Value {
    let project = publication.first().project;
    json!({"schema":"ogen.store.publication-request.v1","audience":origin,"application":gen_cloud::hex(&publication.first().application.0),"project":gen_cloud::hex(&project.project),"sourceDigest":gen_cloud::hex(&project.source_digest),"projectRevision":project.revision,"publisher":gen_cloud::hex(&publication.first().publisher),"artifact":gen_cloud::hex(&publication.first().artifact),"artifacts":publication.artifacts().map(|a|gen_cloud::hex(&a.artifact)).collect::<Vec<_>>(),"setDigest":gen_cloud::hex(&publication.set_digest()),"stageOperations":operations.iter().map(gen_cloud::hex).collect::<Vec<_>>(),"submitOperation":gen_cloud::hex(&submit)})
}
fn publish(args: &[String]) -> Result<(), String> {
    let http = Http::new(&args[1], &args[2])?;
    let grant = PrivateGrant::read(&args[3])?;
    let Prepared { publication, bytes } = prepare(&args[6..])?;
    publication.confirmed(anchor(&args[5])?).map_err(err)?;
    if publication.first().publisher != grant.publisher {
        return Err("publishing_package_publisher_changed".into());
    }
    let operations: Vec<[u8; 32]> = publication
        .artifacts()
        .map(|_| random())
        .collect::<Result<_, _>>()?;
    let submit = random()?;
    let request = journal(&publication, &http.origin, &operations, submit);
    write_new(&args[4], &encode(&request)?)?;
    let facts: Vec<_> = publication.artifacts().collect();
    for (index, fact) in facts.iter().enumerate() {
        let package = bytes
            .iter()
            .find(|b| gen_crypto::digest(b) == fact.artifact)
            .ok_or("publishing_package_binding")?;
        let result = decoded(&grant.post(
            &http,
            "/publishing/stage",
            &publishing::stage(operations[index], package).map_err(err)?,
        )?)?;
        if text(&result, "artifact")? != gen_cloud::hex(&fact.artifact)
            || text(&result, "id")? != gen_cloud::hex(&fact.application.0)
        {
            return Err("publishing_stage_changed".into());
        }
    }
    let selected: Vec<_> = facts.iter().map(|a| a.artifact).collect();
    let response = grant.post(
        &http,
        "/publishing/submit",
        &publishing::submit(submit, &selected).map_err(err)?,
    )?;
    let receipt = publishing::receipt(
        &response,
        publication.first().project,
        publication.first().artifact,
        publication.set_digest(),
    )
    .map_err(err)?;
    write_new(&format!("{}.receipt", args[4]), &response)?;
    print_receipt(receipt);
    Ok(())
}
fn reconcile(args: &[String], withdraw: bool) -> Result<(), String> {
    let http = Http::new(&args[1], &args[2])?;
    let grant = PrivateGrant::read(&args[3])?;
    let request: Value = serde_json::from_slice(&read(&args[4], 8192, true)?)
        .map_err(|_| "publishing_request_file_invalid")?;
    if text(&request, "schema")? != "ogen.store.publication-request.v1"
        || text(&request, "audience")? != http.origin
        || anchor(text(&request, "publisher")?)? != grant.publisher
    {
        return Err("publishing_request_file_binding".into());
    }
    let artifact = anchor(text(&request, "artifact")?)?;
    let set = anchor(text(&request, "setDigest")?)?;
    let project = ProjectRevision {
        project: anchor(text(&request, "project")?)?,
        source_digest: anchor(text(&request, "sourceDigest")?)?,
        revision: number(&request, "projectRevision")?,
    };
    let application = match request.get("application") {
        Some(Value::String(value)) => anchor(value)?,
        None => project.project, // Existing pre-Studio journals used AppId as project id.
        _ => return Err("publishing_request_file_binding".into()),
    };
    let response = if withdraw {
        if anchor(&args[5])? != set {
            return Err("publishing_exact_confirmation_required".into());
        }
        let body = encode(
            &json!({"operationId":gen_cloud::hex(&random()?),"artifact":gen_cloud::hex(&artifact)}),
        )?;
        write_new(&format!("{}.withdraw", args[4]), &body)?;
        grant.post(&http, "/publishing/withdraw", &body)?
    } else {
        grant.post(
            &http,
            "/publishing/reconcile",
            &publishing::reconcile(artifact).map_err(err)?,
        )?
    };
    let observed = decoded(&response)?;
    if !withdraw
        && observed.get("schema").and_then(Value::as_str) == Some("ogen.store.staging-status.v1")
    {
        if text(&observed, "artifact")? != gen_cloud::hex(&artifact)
            || text(&observed, "publisher")? != gen_cloud::hex(&grant.publisher)
            || text(&observed, "id")? != gen_cloud::hex(&application)
        {
            return Err("publishing_staging_binding_changed".into());
        }
        println!(
            "{}",
            json!({"artifact":gen_cloud::hex(&artifact),"stage_observed":true,"publication_outcome":"not_observed","automatic_retry":false})
        );
        return Ok(());
    }
    let receipt = publishing::receipt(&response, project, artifact, set).map_err(err)?;
    print_receipt(receipt);
    Ok(())
}
pub(super) fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str){
        Some("cloud-publisher-enroll") if args.len()==9=>publisher(args,false),
        Some("cloud-publisher-grant") if args.len()==10=>publisher(args,true),
        Some("cloud-publisher-revoke") if args.len()==6=>{
            let mut password=super::super::password()?;let mut runtime=unlock(&args[1],&mut password)?;let http=Http::new(&args[2],&args[3])?;let session=login(&mut runtime,&http,&args[4],Purpose::Login)?;let grant=PrivateGrant::read(&args[5])?;
            let response=http.post("/publishing/revoke",&encode(&json!({"grantId":gen_cloud::hex(&grant.grant),"epoch":grant.epoch}))?,Some(&session))?;let value=decoded(&response)?;if value.get("revoked")!=Some(&Value::Bool(true)){return Err("publishing_revoke_refused".into());}http.post("/identity/logout",b"{}",Some(&session))?;println!("{}",json!({"grant_revoked":true}));Ok(())
        },
        Some("store-review") if (2..=3).contains(&args.len())=>review(&args[1..]),
        Some("store-validate") if args.len()==5=>validate(args),
        Some("store-enroll") if args.len()==4=>{let http=Http::new(&args[1],&args[2])?;let grant=PrivateGrant::read(&args[3])?;let body=encode(&json!({"operationId":gen_cloud::hex(&random()?)}))?;let value=decoded(&grant.post(&http,"/publishing/enroll",&body)?)?;println!("{}",json!({"publisher":text(&value,"publisher")?,"approved":value.get("approved")==Some(&Value::Bool(true)),"human_validation_required":value.get("approved")!=Some(&Value::Bool(true))}));Ok(())},
        Some("store-publish") if (7..=8).contains(&args.len())=>publish(args),
        Some("store-reconcile") if args.len()==5=>reconcile(args,false),
        Some("store-withdraw") if args.len()==6=>reconcile(args,true),
        _=>Err("usage: cloud-publisher-enroll <closed-image> <cloud-origin> <cloud-CA> <address> <store-origin> <key-id> <material-version> <label> | cloud-publisher-grant <same arguments> <new-private-grant-file> | cloud-publisher-revoke <closed-image> <cloud-origin> <cloud-CA> <address> <private-grant-file> | store-review <package> [second-ISA-package] | store-enroll <store-origin> <store-CA> <private-grant-file> | store-publish <store-origin> <store-CA> <private-grant-file> <new-request-file> <exact-set-digest> <package> [second-ISA-package] | store-reconcile <store-origin> <store-CA> <private-grant-file> <request-file> | store-withdraw <same arguments> <exact-set-digest>; Cloud profile password on stdin. An uncertain publication must be reconciled, never automatically repeated.".into())
    }
}
