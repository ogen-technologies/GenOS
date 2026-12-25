use crate::{
    Configuration, Error,
    resident::{
        self, Authority, Endpoint, NetworkOwner, SharedNetwork, StreamChannel, StreamState,
    },
};
use core::{future::poll_fn, task::Poll};
use embedded_io_async::{ErrorType, Read, Write};
use gen_hal::services::NetworkDevice;

/// One admitted stream on a shared link. No RefCell guard survives an await.
/// All connections sharing a link must be constructed with `on`, not independent
/// cloned drivers. `new` is the compatibility entry for an exclusive link.
pub struct Connection<D: NetworkDevice> {
    network: SharedNetwork<D>,
    channel: StreamChannel,
    clock: fn() -> u64,
}
impl<D: NetworkDevice> Connection<D> {
    pub fn new(
        device: D,
        config: Configuration,
        clock: fn() -> u64,
        seed: u64,
    ) -> Result<Self, Error> {
        if config.local_port < 49152 {
            return Err(Error::Configuration);
        }
        let now = clock();
        let owner = NetworkOwner::new(
            device,
            resident::Configuration {
                medium: resident::LinkMedium::Ethernet,
                ipv4: Some((config.address, config.prefix)),
                ipv6: None,
                gateway4: Some(config.gateway),
                gateway6: None,
            },
            resident::Epochs {
                application: 1,
                system: 1,
            },
            now,
            seed,
        )
        .map_err(convert)?;
        Self::on(
            SharedNetwork::new(owner),
            Authority::Application,
            config.local_port,
            Endpoint {
                address: resident::Address::V4(config.server),
                port: config.port,
            },
            now.checked_add(150_000).ok_or(Error::Configuration)?,
            clock,
        )
    }
    /// The trusted supervisor admits the endpoint, scope, authority and deadline.
    /// This function cannot choose a different driver/interface for TLS traffic.
    pub fn on(
        network: SharedNetwork<D>,
        authority: Authority,
        local_port: u16,
        peer: Endpoint,
        expires_ms: u64,
        clock: fn() -> u64,
    ) -> Result<Self, Error> {
        let channel = network
            .with(|o| o.open_stream(authority, local_port, peer, expires_ms, clock()))
            .map_err(convert)?;
        Ok(Self {
            network,
            channel,
            clock,
        })
    }
    pub fn network(&self) -> SharedNetwork<D> {
        self.network.clone()
    }
    pub(crate) fn clock_fn(&self) -> fn() -> u64 {
        self.clock
    }
    pub fn deadline_ms(&self) -> Result<Option<u64>, Error> {
        self.network
            .with(|o| Ok(o.next_deadline_ms()))
            .map_err(convert)
    }
    fn progress(&self) -> Result<u64, Error> {
        let now = (self.clock)();
        self.network.poll(now).map_err(convert)?;
        Ok(now)
    }
    pub async fn connected(&mut self) -> Result<(), Error> {
        poll_fn(|_| {
            let now = match self.progress() {
                Ok(n) => n,
                Err(e) => return Poll::Ready(Err(e)),
            };
            match self.network.with(|o| o.stream_state(self.channel, now)) {
                Ok(StreamState::Established) => Poll::Ready(Ok(())),
                Ok(StreamState::Connecting) | Err(resident::Error::Busy) => Poll::Pending,
                Ok(_) => Poll::Ready(Err(Error::Closed)),
                Err(e) => Poll::Ready(Err(convert(e))),
            }
        })
        .await
    }
}
impl<D: NetworkDevice> Drop for Connection<D> {
    fn drop(&mut self) {
        // No public callback exposes a borrow of the SharedNetwork owner.
        let _ = self.network.with(|o| o.close_stream(self.channel));
    }
}
impl<D: NetworkDevice> ErrorType for Connection<D> {
    type Error = Error;
}
impl<D: NetworkDevice> Read for Connection<D> {
    async fn read(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        if output.is_empty() {
            return Ok(0);
        }
        poll_fn(|_| {
            let now = match self.progress() {
                Ok(n) => n,
                Err(e) => return Poll::Ready(Err(e)),
            };
            match self
                .network
                .with(|o| o.read_stream(self.channel, output, now))
            {
                Ok(Some(n)) => Poll::Ready(Ok(n)),
                Ok(None) | Err(resident::Error::Busy) => Poll::Pending,
                Err(e) => Poll::Ready(Err(convert(e))),
            }
        })
        .await
    }
}
impl<D: NetworkDevice> Write for Connection<D> {
    async fn write(&mut self, input: &[u8]) -> Result<usize, Error> {
        if input.is_empty() {
            return Ok(0);
        }
        poll_fn(|_| {
            let now = match self.progress() {
                Ok(n) => n,
                Err(e) => return Poll::Ready(Err(e)),
            };
            match self
                .network
                .with(|o| o.write_stream(self.channel, input, now))
            {
                Ok(0) | Err(resident::Error::Busy) => Poll::Pending,
                Ok(n) => Poll::Ready(Ok(n)),
                Err(e) => Poll::Ready(Err(convert(e))),
            }
        })
        .await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        poll_fn(|_| {
            let now = match self.progress() {
                Ok(n) => n,
                Err(e) => return Poll::Ready(Err(e)),
            };
            match self.network.with(|o| o.stream_pending(self.channel, now)) {
                Ok(0) => Poll::Ready(Ok(())),
                Ok(_) | Err(resident::Error::Busy) => Poll::Pending,
                Err(e) => Poll::Ready(Err(convert(e))),
            }
        })
        .await
    }
}
fn convert(error: resident::Error) -> Error {
    match error {
        resident::Error::Configuration => Error::Configuration,
        resident::Error::Revoked | resident::Error::Closed => Error::Closed,
        resident::Error::Capacity | resident::Error::TooLarge | resident::Error::BufferTooSmall => {
            Error::Capacity
        }
        resident::Error::Clock => Error::Timeout,
        resident::Error::Device | resident::Error::Busy => Error::Device,
    }
}
