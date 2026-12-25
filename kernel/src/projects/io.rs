//! Background composition of project effects on the shared service owners.
//! No driver, permission, credential or destination is chosen by a view.
use crate::{platform, service, timer};
use alloc::vec::Vec;
use core::task::Poll;
use gen_app_contract::{
    AppError, Resource, Text,
    notifications::{application::Command, management::Receipt},
};
use gen_apps::ApplicationManager;
use gen_hal::Platform;
use gen_project_connectors::{
    admitted::{self, Notification, Open, Scope},
    transport::{
        Credentials,
        network::{NetworkPort, PlainEndpoint, TlsEndpoint},
    },
};
use gen_project_runtime::Failure;
use gen_studio::{Authentication, Connection};
use zeroize::Zeroizing;
pub(crate) type Io = admitted::Io<NetworkPort>;
/// Explicit deployment bindings, outside signed project input. DNS results may
/// later populate this same boundary after the shared resolver's admission.
/// A literal IP still requires a configured cleartext/CA policy for that port.
pub(crate) struct Binding {
    pub host: Text<253>,
    pub port: u16,
    pub address: [u8; 4],
    pub root: Vec<u8>,
    pub allow_cleartext: bool,
}
pub(crate) struct Bindings {
    items: Vec<Binding>,
}
impl Bindings {
    pub fn configured() -> Result<Self, AppError> {
        mod declared {
            include!(concat!(env!("OUT_DIR"), "/project_bindings.rs"));
        }
        let mut items = Vec::with_capacity(declared::ENTRIES.len());
        for entry in declared::ENTRIES {
            items.push(Binding {
                host: Text::new(entry.host)?,
                port: entry.port,
                address: entry.ip,
                root: entry.root.to_vec(),
                allow_cleartext: entry.allow_cleartext,
            });
        }
        Self::new(items)
    }
    pub fn new(items: Vec<Binding>) -> Result<Self, AppError> {
        if items.len() > 32 {
            return Err(AppError::Capacity);
        }
        for (i, b) in items.iter().enumerate() {
            if b.port == 0
                || b.host.is_empty()
                || gen_network::dns::Name::parse(b.host.as_str()).is_err()
                || b.address[0] == 0
                || b.address[0] >= 224
                || b.address == [255; 4]
                || b.root.len() > 8192
                || items[..i].iter().any(|a| {
                    a.host.as_str().eq_ignore_ascii_case(b.host.as_str()) && a.port == b.port
                })
            {
                return Err(AppError::Invalid);
            }
        }
        Ok(Self { items })
    }
    pub fn empty() -> Self {
        Self { items: Vec::new() }
    }
    fn find(&self, connection: &Connection) -> Option<&Binding> {
        self.items.iter().find(|b| {
            b.host
                .as_str()
                .eq_ignore_ascii_case(connection.host.as_str())
                && b.port == connection.port
        })
    }
}
pub(crate) struct Backend<'a> {
    pub runtime: &'a mut gen_runtime::Runtime<platform::Block>,
    pub applications: &'a mut ApplicationManager,
    pub network: &'a mut service::network::Network,
    pub bindings: &'a Bindings,
    pub policy_revision: u64,
    /// Current project/session/revision check supplied by the Projects owner.
    pub scope_current: &'a dyn Fn(Scope) -> bool,
}
impl Backend<'_> {
    fn authority(&mut self, scope: Scope, resource: Resource) -> bool {
        if scope.epoch != service::epoch()
            || !service::operation_current()
            || !self.runtime.unlocked()
            || self.applications.policy().locked()
            || self.applications.policy().privacy_revision() != self.policy_revision
            || !(self.scope_current)(scope)
        {
            return false;
        }
        let Ok(record) = self.applications.validate_instance(scope.instance) else {
            return false;
        };
        if record.id != scope.application || !record.manifest.permissions.contains(resource) {
            return false;
        }
        // Opening validates foreground mode, expiry, global kills and remaining uses
        // without spending a new use on every packet. Dispatch consumes exactly once.
        self.applications
            .trusted_policy_mut()
            .open(scope.instance.subject, resource, timer::seconds())
            .is_ok()
    }
}
impl admitted::Backend<NetworkPort> for Backend<'_> {
    fn current(&mut self, scope: Scope) -> bool {
        if scope.epoch != service::epoch()
            || !service::operation_current()
            || !self.runtime.unlocked()
            || self.applications.policy().locked()
            || self.applications.policy().privacy_revision() != self.policy_revision
            || !(self.scope_current)(scope)
        {
            return false;
        }
        self.applications
            .validate_instance(scope.instance)
            .is_ok_and(|r| r.id == scope.application)
    }
    fn request_current(&mut self, scope: Scope) -> bool {
        if !<Self as admitted::Backend<NetworkPort>>::current(self, scope) {
            return false;
        }
        let policy = self.applications.policy();
        let rule = policy.rule(scope.instance.subject, Resource::Internet);
        !policy.killed(Resource::Internet)
            && rule.mode != gen_app_contract::Mode::Deny
            && rule.expires_at.is_none_or(|t| timer::seconds() < t)
            && (rule.mode != gen_app_contract::Mode::Foreground
                || policy.foreground() == Some(scope.instance.subject))
    }
    fn open(
        &mut self,
        scope: Scope,
        connection: &Connection,
    ) -> Result<Open<NetworkPort>, Failure> {
        if !self.authority(scope, Resource::Internet) {
            return Err(Failure::Denied);
        }
        let literal = connection
            .host
            .as_str()
            .parse::<core::net::Ipv4Addr>()
            .ok()
            .filter(|ip| !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast())
            .map(|ip| Binding {
                host: connection.host,
                port: connection.port,
                address: ip.octets(),
                root: Vec::new(),
                allow_cleartext: connection.allow_cleartext,
            });
        let binding = self
            .bindings
            .find(connection)
            .or(literal.as_ref())
            .ok_or(Failure::Unavailable)?;
        if connection.tls && binding.root.is_empty()
            || !connection.tls && (!connection.allow_cleartext || !binding.allow_cleartext)
        {
            return Err(Failure::Denied);
        }
        let credentials = if connection.authentication == Authentication::None {
            Credentials::None
        } else {
            let credential_scope = gen_app_contract::project_credentials::Scope {
                application: scope.application,
                instance: scope.instance,
                epoch: scope.epoch,
                project: scope.project,
                revision: scope.revision,
                connection: connection.id.0,
                slot: match connection.authentication {
                    Authentication::Bearer(slot)
                    | Authentication::Basic(slot)
                    | Authentication::ClientCertificate(slot) => slot,
                    Authentication::None => 0,
                },
            };
            match self
                .runtime
                .resolve_project_credential(
                    self.applications,
                    credential_scope,
                    connection,
                    service::epoch(),
                )
                .map_err(|error| match error {
                    AppError::NotFound | AppError::Unsupported => Failure::Unavailable,
                    AppError::Capacity => Failure::Busy,
                    _ => Failure::Denied,
                })? {
                gen_runtime::project_credentials::Resolved::Bearer { slot, token } => {
                    Credentials::Bearer { slot, token }
                }
                gen_runtime::project_credentials::Resolved::Basic {
                    slot,
                    username,
                    password,
                } => Credentials::Basic {
                    slot,
                    username,
                    password,
                },
            }
        };
        let now = timer::seconds();
        let lease = self
            .applications
            .trusted_policy_mut()
            .open(scope.instance.subject, Resource::Internet, now)
            .map_err(|_| Failure::Denied)?;
        self.applications
            .trusted_policy_mut()
            .authorize(scope.instance.subject, &lease, now)
            .map_err(|_| Failure::Denied)?;
        let mut entropy = Zeroizing::new([0u8; 64]);
        gen_crypto::random(entropy.as_mut()).map_err(|_| Failure::Unavailable)?;
        let mut stream_seed = Zeroizing::new([0; 32]);
        stream_seed.copy_from_slice(&entropy[..32]);
        let mut driver_seed = Zeroizing::new([0; 32]);
        driver_seed.copy_from_slice(&entropy[32..]);
        let stream = self
            .network
            .application_stream(binding.address, binding.port)
            .map_err(map)?;
        let port = if connection.tls {
            let utc = platform::Active::status()
                .utc_seconds
                .filter(|t| *t >= 1_700_000_000)
                .ok_or(Failure::Unavailable)?;
            NetworkPort::tls(
                stream,
                TlsEndpoint {
                    host: binding.host.as_str(),
                    port: binding.port,
                    root: &binding.root,
                    utc,
                },
                &mut stream_seed,
            )
        } else {
            NetworkPort::plain(
                stream,
                PlainEndpoint {
                    host: binding.host.as_str(),
                    port: binding.port,
                    allow_cleartext: binding.allow_cleartext,
                },
            )
        }
        .map_err(|_| Failure::Unavailable)?;
        Ok(Open {
            port,
            credentials,
            seed: driver_seed,
        })
    }
    fn notification(&mut self, scope: Scope, command: Notification<'_>) -> Result<u64, Failure> {
        if !self.authority(scope, Resource::Notifications) {
            return Err(Failure::Denied);
        }
        let command = match command {
            Notification::Register => Command::Register {
                channel: 1,
                label: Text::literal("Projet"),
            },
            Notification::Publish {
                title,
                body,
                sequence: _,
            } => Command::Publish {
                channel: 1,
                sequence: self
                    .runtime
                    .next_notification_sequence(
                        self.applications,
                        scope.instance,
                        1,
                        timer::seconds(),
                    )
                    .map_err(map)?,
                title: Text::new(title).map_err(map)?,
                body: Text::new(body).map_err(map)?,
            },
        };
        self.runtime
            .submit_notification(self.applications, scope.instance, command, timer::seconds())
            .map_err(map)
    }
    fn notification_status(&mut self, scope: Scope, ticket: u64) -> Poll<Result<(), Failure>> {
        if !<Self as admitted::Backend<NetworkPort>>::current(self, scope) {
            return Poll::Ready(Err(Failure::Denied));
        }
        match self.runtime.notification_status(
            self.applications,
            scope.instance,
            ticket,
            timer::seconds(),
        ) {
            Ok(Receipt::Queued) => Poll::Pending,
            Ok(Receipt::Committed { .. } | Receipt::Unchanged { .. }) => Poll::Ready(Ok(())),
            Ok(Receipt::Rejected(error)) => Poll::Ready(Err(map(error))),
            Err(error) => Poll::Ready(Err(map(error))),
        }
    }
}
fn map(error: AppError) -> Failure {
    match error {
        AppError::Busy | AppError::Capacity => Failure::Busy,
        AppError::Unsupported => Failure::Unavailable,
        AppError::Storage => Failure::Indeterminate,
        AppError::Invalid => Failure::Invalid,
        _ => Failure::Denied,
    }
}
