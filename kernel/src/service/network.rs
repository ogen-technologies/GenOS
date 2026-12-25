//! One lazy link owner for the supervisor context. A Store request owns only a
//! stream, never the device. All borrowers live in this same scheduler context;
//! neither a SharedNetwork nor its internal RefCell crosses actor boundaries.
use crate::{platform, timer};
use core::sync::atomic::{AtomicU64, Ordering};
use gen_app_contract::AppError;
use gen_hal::Platform;
use gen_network::{
    Connection,
    resident::{
        Address, Authority, Configuration, Endpoint, Epochs, LinkMedium, NetworkOwner,
        SharedNetwork,
    },
};

type Device = <platform::Active as Platform>::Network;
static IRQ_GENERATION: AtomicU64 = AtomicU64::new(0);

pub(super) fn interrupt_generation() -> u64 {
    IRQ_GENERATION.load(Ordering::Acquire)
}
pub(super) fn acknowledge_interrupt() {
    // CPU0 IRQ metadata only. Exhaustion must not make an old sleep snapshot
    // current again; no packet bytes, I/O or service borrow enters this path.
    if IRQ_GENERATION
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
        .is_err()
    {
        crate::halt();
    }
}
fn interrupt_source() -> Option<u64> {
    Some(interrupt_generation())
}

pub(crate) struct Network {
    link: Option<SharedNetwork<Device>>,
    epochs: Epochs,
    access_epoch: u64,
    failed: bool,
}

impl Network {
    pub const fn new() -> Self {
        Self {
            link: None,
            epochs: Epochs {
                application: 1,
                system: 1,
            },
            access_epoch: 1,
            failed: false,
        }
    }

    /// Called only after the service's current policy and scope admission. The
    /// destination is trusted configuration, not a URL supplied by an app.
    pub fn application_stream(
        &mut self,
        address: [u8; 4],
        port: u16,
    ) -> Result<Connection<Device>, AppError> {
        let deadline = timer::milliseconds()
            .checked_add(150_000)
            .ok_or(AppError::Invalid)?;
        self.stream(Authority::Application, address, port, deadline)
    }
    /// Receive-only Push owns one System stream; presentation lock only revokes
    /// Application. Internet disable/fault/terminal shutdown still revoke System.
    pub fn system_stream(
        &mut self,
        address: [u8; 4],
        port: u16,
        expires_ms: u64,
    ) -> Result<Connection<Device>, AppError> {
        let now = timer::milliseconds();
        if expires_ms <= now || expires_ms - now > 86_400_000 {
            return Err(AppError::Invalid);
        }
        self.stream(Authority::System, address, port, expires_ms)
    }
    fn stream(
        &mut self,
        authority: Authority,
        address: [u8; 4],
        port: u16,
        deadline: u64,
    ) -> Result<Connection<Device>, AppError> {
        if self.failed || !super::operation_current() {
            return Err(AppError::Denied);
        }
        if self.link.is_none() {
            let route = platform::Active::network_route().ok_or(AppError::Unsupported)?;
            let mut seed = zeroize::Zeroizing::new([0; 8]);
            getrandom::fill(seed.as_mut()).map_err(|_| AppError::Authentication)?;
            // SAFETY: this supervisor owns the sole instance. Borrowers only
            // receive streams from this retained owner, and never initialize
            // another driver on its DMA reservations.
            let device =
                unsafe { platform::Active::init_network() }.map_err(|_| AppError::Unsupported)?;
            let mut owner = NetworkOwner::new(
                device,
                Configuration {
                    medium: LinkMedium::Ethernet,
                    ipv4: Some((route.address, route.prefix)),
                    ipv6: None,
                    gateway4: Some(route.gateway),
                    gateway6: None,
                },
                self.epochs,
                timer::milliseconds(),
                u64::from_le_bytes(*seed),
            )
            .map_err(|_| AppError::Unsupported)?;
            owner
                .set_interrupt_source(interrupt_source)
                .map_err(|_| AppError::Unsupported)?;
            self.link = Some(SharedNetwork::new(owner));
        }
        let mut random_port = zeroize::Zeroizing::new([0; 2]);
        getrandom::fill(random_port.as_mut()).map_err(|_| AppError::Authentication)?;
        let local_port = 49_152 + u16::from_le_bytes(*random_port) % 16_384;
        if !super::operation_current() {
            return Err(AppError::Denied);
        }
        Connection::on(
            self.link.as_ref().ok_or(AppError::Unsupported)?.clone(),
            authority,
            local_port,
            Endpoint {
                address: Address::V4(address),
                port,
            },
            deadline,
            timer::milliseconds,
        )
        .map_err(|_| AppError::Busy)
    }

    pub fn revoke_application(&mut self) {
        self.epochs.application = self
            .epochs
            .application
            .checked_add(1)
            .unwrap_or_else(|| crate::halt());
        if let Some(link) = &self.link
            && link
                .revoke(Authority::Application, self.epochs.application)
                .is_err()
        {
            // Reentrant ownership here would be a kernel invariant failure,
            // not permission to continue publishing private network buffers.
            crate::halt();
        }
    }

    pub fn synchronize(&mut self, access_epoch: u64) {
        if self.access_epoch != access_epoch {
            self.revoke_application();
            self.access_epoch = access_epoch;
        }
    }

    pub(super) fn status(&self) -> &'static str {
        if self.failed {
            "indisponible"
        } else if self.link.is_some() {
            "initialisé"
        } else {
            "en attente"
        }
    }
    pub(super) fn restart(&mut self) {
        self.revoke_all();
        self.link = None;
        self.failed = false;
    }
    pub fn revoke_all(&mut self) {
        self.revoke_application();
        self.revoke_system();
    }

    pub fn revoke_system(&mut self) {
        self.epochs.system = self
            .epochs
            .system
            .checked_add(1)
            .unwrap_or_else(|| crate::halt());
        if let Some(link) = &self.link
            && link.revoke(Authority::System, self.epochs.system).is_err()
        {
            crate::halt();
        }
    }

    pub fn poll(&mut self) {
        if self.failed || !super::operation_current() {
            return;
        }
        if let Some(link) = &self.link
            && link.poll(timer::milliseconds()).is_err()
        {
            self.revoke_all();
            self.failed = true;
        }
    }

    pub fn delay_us(&self) -> Option<u64> {
        if self.failed {
            return None;
        }
        self.link
            .as_ref()?
            .next_deadline_ms()
            .ok()
            .flatten()
            .map(|at| {
                at.saturating_sub(timer::milliseconds())
                    .saturating_mul(1_000)
            })
    }
}
