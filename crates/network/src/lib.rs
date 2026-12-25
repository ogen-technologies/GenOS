#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod dns;
pub mod download;
pub mod http;
pub mod http_stream;
pub mod json;
pub mod protected;
pub mod resident;
mod tcp;
mod tls;
pub mod websocket;
pub use embedded_tls::{Aes128GcmSha256, TlsConfig, TlsConnection, TlsContext};
pub use tcp::Connection;
pub use tls::Provider;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Configuration,
    Device,
    Timeout,
    Closed,
    Protocol,
    Capacity,
    Tls,
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::write!(f, "{self:?}")
    }
}
impl core::error::Error for Error {}
impl embedded_io_async::Error for Error {
    fn kind(&self) -> embedded_io_async::ErrorKind {
        embedded_io_async::ErrorKind::Other
    }
}
#[derive(Clone, Copy)]
pub struct Configuration {
    pub address: [u8; 4],
    pub prefix: u8,
    pub gateway: [u8; 4],
    pub server: [u8; 4],
    pub port: u16,
    pub local_port: u16,
}
/// No redirects, ambient credentials or automatic publisher approval. The caller
/// owns cancellation and the verified package review after download.
pub struct Request<'a> {
    pub epoch: u64,
    pub root: &'a [u8],
    pub host: &'a str,
    pub path: &'a str,
}
pub async fn fetch<D: gen_hal::services::NetworkDevice>(
    device: D,
    config: Configuration,
    clock: fn() -> u64,
    request: Request<'_>,
    seed: &mut [u8; 32],
) -> Result<http::Response, Error> {
    use rand_core::RngCore;
    let Request {
        epoch,
        root,
        host,
        path,
    } = request;
    let mut provider = Provider::new(root, epoch, seed)?;
    let random = embedded_tls::CryptoProvider::rng(&mut provider).next_u64();
    let connection = Connection::new(device, config, clock, random)?;
    fetch_connection(connection, provider, host, path, None).await
}

/// Fetch on a stream already admitted by the trusted link owner. The stream
/// captures its authority and epoch before this future is constructed. A late
/// first poll therefore cannot open a new stream after session revocation.
pub async fn fetch_on<D: gen_hal::services::NetworkDevice>(
    connection: Connection<D>,
    request: Request<'_>,
    seed: &mut [u8; 32],
) -> Result<http::Response, Error> {
    let provider = Provider::new(request.root, request.epoch, seed)?;
    fetch_connection(connection, provider, request.host, request.path, None).await
}

/// Same pinned TLS and cancellation boundary, with explicit public application
/// context for APIs that admit native clients through browser-origin policy.
pub async fn fetch_application_on<D: gen_hal::services::NetworkDevice>(
    connection: Connection<D>,
    request: Request<'_>,
    context: http::BrowserContext<'_>,
    seed: &mut [u8; 32],
) -> Result<http::Response, Error> {
    let _ = http::application_request(request.host, request.path, context)?;
    let provider = Provider::new(request.root, request.epoch, seed)?;
    fetch_connection(
        connection,
        provider,
        request.host,
        request.path,
        Some(context),
    )
    .await
}

async fn fetch_connection<D: gen_hal::services::NetworkDevice>(
    mut connection: Connection<D>,
    mut provider: Provider<'_>,
    host: &str,
    path: &str,
    context: Option<http::BrowserContext<'_>>,
) -> Result<http::Response, Error> {
    connection.connected().await?;
    let mut read = zeroize::Zeroizing::new(alloc::vec![0;18432]);
    let mut write = zeroize::Zeroizing::new(alloc::vec![0;18432]);
    let settings = TlsConfig::new().with_server_name(host);
    let mut tls = TlsConnection::new(connection, &mut read, &mut write);
    tls.open(TlsContext::new(&settings, &mut provider))
        .await
        .map_err(|_| Error::Tls)?;
    // Drop erases this stream's queues without resetting other admitted users
    // of the same physical link.
    http::exchange_context(&mut tls, host, path, context).await
}

/// Same TLS ownership/cancellation rules as catalogue fetches, streaming to a
/// service-owned inactive slot. Does not install, reboot or grant trust.
pub async fn download<D: gen_hal::services::NetworkDevice, T: download::Sink>(
    device: D,
    config: Configuration,
    clock: fn() -> u64,
    request: Request<'_>,
    seed: &mut [u8; 32],
    range: download::Range,
    sink: &mut T,
) -> Result<(), Error> {
    use rand_core::RngCore;
    range.validate()?;
    let mut provider = Provider::new(request.root, request.epoch, seed)?;
    let random = embedded_tls::CryptoProvider::rng(&mut provider).next_u64();
    let mut connection = Connection::new(device, config, clock, random)?;
    connection.connected().await?;
    let mut read = zeroize::Zeroizing::new(alloc::vec![0;18432]);
    let mut write = zeroize::Zeroizing::new(alloc::vec![0;18432]);
    let settings = TlsConfig::new().with_server_name(request.host);
    let mut tls = TlsConnection::new(connection, &mut read, &mut write);
    tls.open(TlsContext::new(&settings, &mut provider))
        .await
        .map_err(|_| Error::Tls)?;
    download::exchange(&mut tls, request.host, request.path, range, sink).await
}
