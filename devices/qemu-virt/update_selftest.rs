//! Disposable QEMU integration only, running on the service stack. The UI has
//! no transport/storage owner and physical BSPs do not expose this capability.
use crate::{console::Console, platform, scheduler, timer};
use alloc::boxed::Box;
use core::{
    fmt::Write,
    future::Future,
    task::{Context, Poll, Waker},
};
use gen_hal::{Platform, update::UpdateStorage};
use gen_update::{
    metadata::{self, TrustedRoot},
    transaction::{InstallConsent, Journal, Update},
};
use ogen_qemu_update::Store;
mod config {
    include!(concat!(env!("OUT_DIR"), "/update_config.rs"));
}
mod endpoint {
    include!(concat!(env!("OUT_DIR"), "/store_config.rs"));
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    timestamp: serde_json::Value,
    snapshot: serde_json::Value,
    targets: serde_json::Value,
    target: alloc::string::String,
}
struct Sink(gen_update::transaction::Staging<Store<platform::Block>>);
impl gen_network::download::Sink for Sink {
    async fn append(&mut self, bytes: &[u8]) -> Result<(), gen_network::Error> {
        self.0.append(bytes).map_err(|_| gen_network::Error::Device)
    }
}
fn network(
    seed: &mut [u8; 32],
) -> Result<
    (
        <platform::Active as Platform>::Network,
        gen_network::Configuration,
    ),
    &'static str,
> {
    getrandom::fill(seed).map_err(|_| "entropy")?;
    let route = platform::Active::network_route().ok_or("route")?;
    // SAFETY: the service owns the sole network request; each completed future
    // drops and resets the transport before the next request is initialized.
    let device = unsafe { platform::Active::init_network() }.map_err(|_| "network")?;
    Ok((
        device,
        gen_network::Configuration {
            address: route.address,
            prefix: route.prefix,
            gateway: route.gateway,
            server: endpoint::IP,
            port: endpoint::PORT,
            local_port: 49152 + (u16::from_le_bytes([seed[0], seed[1]]) % 16384),
        },
    ))
}
async fn exercise() -> Result<(), &'static str> {
    // SAFETY: selftest replaces service bootstrap; no other block driver exists.
    let disk = unsafe { platform::Active::init_block() }.map_err(|_| "block")?;
    let mut store = Store::open(disk).map_err(|_| "reference disk")?;
    if cfg!(feature = "update-health-selftest") {
        let pending = store.pending().ok_or("trial absent")?;
        store.confirm_trial(pending).map_err(|_| "health ack")?;
        let _ = writeln!(Console, "UPDATE_HEALTH_CONFIRMED {}", pending.sequence);
        return Ok(());
    }
    let trust = TrustedRoot::bootstrap(
        config::ROOT,
        gen_update::unhex(config::PIN).map_err(|_| "pin")?,
    )
    .map_err(|_| "root")?;
    let now = platform::Active::status()
        .utc_seconds
        .ok_or("trusted time")?;
    let mut seed = zeroize::Zeroizing::new([0; 32]);
    let (device, network) = network(&mut seed)?;
    let response = gen_network::fetch(
        device,
        network,
        timer::milliseconds,
        gen_network::Request {
            epoch: now,
            root: endpoint::ROOT,
            host: endpoint::HOST,
            path: "/bundle.json",
        },
        &mut seed,
    )
    .await
    .map_err(|_| "metadata transport")?;
    if response.content != gen_network::http::Content::Json
        || response.body.len() > 4 * metadata::METADATA_LIMIT
    {
        return Err("metadata bound");
    }
    let bundle: Bundle = serde_json::from_slice(&response.body).map_err(|_| "bundle")?;
    let (target, checkpoint) = metadata::verify(
        &trust,
        &metadata::canonical(&bundle.timestamp).map_err(|_| "timestamp")?,
        &metadata::canonical(&bundle.snapshot).map_err(|_| "snapshot")?,
        &metadata::canonical(&bundle.targets).map_err(|_| "targets")?,
        &store.checkpoint().map_err(|_| "checkpoint")?,
        now,
        &bundle.target,
    )
    .map_err(|_| "signed chain")?;
    let installed: gen_update::Release =
        serde_json::from_slice(config::INSTALLED).map_err(|_| "installed")?;
    let hash = target.hash();
    let total = target.length();
    store
        .save_checkpoint(&checkpoint)
        .map_err(|_| "persist checkpoint")?;
    let update = if store.journal().is_empty() {
        Update::begin(target, &installed, "", &mut store)
    } else {
        Update::resume(
            target,
            &installed,
            "",
            Journal::decode(store.journal()).map_err(|_| "journal")?,
            &store,
        )
    }
    .map_err(|_| "update admission")?;
    let mut sink = Sink(gen_update::transaction::Staging::new(store, update));
    while sink.0.update.journal().offset < total {
        let offset = sink.0.update.journal().offset;
        let (device, configuration) = self::network(&mut seed)?;
        gen_network::download(
            device,
            configuration,
            timer::milliseconds,
            gen_network::Request {
                epoch: now,
                root: endpoint::ROOT,
                host: endpoint::HOST,
                path: "/image",
            },
            &mut seed,
            gen_network::download::Range { offset, total },
            &mut sink,
        )
        .await
        .map_err(|error| {
            let _ = writeln!(
                Console,
                "UPDATE_TRANSPORT {error:?} offset={}",
                sink.0.update.journal().offset
            );
            "image transport"
        })?;
        sink.0.flush_pending().map_err(|_| "durable range tail")?;
        let _ = writeln!(
            Console,
            "UPDATE_RANGE_DURABLE {}",
            sink.0.update.journal().offset
        );
    }
    sink.0.flush_pending().map_err(|_| "final durable tail")?;
    let mut sink = sink.0;
    let mut scratch = alloc::vec![0;gen_update::CHUNK_BYTES];
    if sink.update.journal().phase == gen_update::transaction::Phase::Downloading {
        sink.update
            .finish(&mut sink.store, &mut scratch)
            .map_err(|_| "readback")?;
    }
    if sink.store.pending().is_some() {
        return Err("activation before consent");
    }
    let _ = writeln!(Console, "UPDATE_DOWNLOADED_NO_ACTIVATION");
    if config::CONSENT {
        sink.update
            .activate(
                &mut sink.store,
                InstallConsent::confirmed_by_user(hash),
                &mut scratch,
            )
            .map_err(|_| "activation")?;
        let _ = writeln!(Console, "UPDATE_TRIAL_ARMED");
    }
    Ok(())
}
pub fn run() {
    let mut future = Box::pin(exercise());
    loop {
        match future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Pending => scheduler::sleep_service(Some(1000), || true),
            Poll::Ready(result) => {
                let _ = writeln!(Console, "UPDATE_SELFTEST_RESULT {result:?}");
                break;
            }
        }
    }
    loop {
        scheduler::sleep_service(None, || true);
    }
}
