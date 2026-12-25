#![cfg(feature = "network")]
use gen_telephony::{
    Error,
    carrier::{HttpUrl, RouteChoice},
    esim::{
        network::{Https, Routes},
        service::{Service, UnavailableApdu},
    },
};

struct NoRoutes;
impl Routes for NoRoutes {
    type Device = gen_hal::services::Unavailable;
    fn connect(
        &mut self,
        _: RouteChoice<'_>,
        _: &HttpUrl,
        _: u64,
    ) -> Result<gen_network::Connection<Self::Device>, Error> {
        Err(Error::Unavailable)
    }
    fn trust(
        &mut self,
        _: &str,
        _: &mut [u8; 32],
    ) -> Result<gen_telephony::mms::network::Trust<'_>, Error> {
        Err(Error::Unavailable)
    }
}

#[test]
fn one_fixed_background_owner_stays_within_64_kib_before_http_allocations() {
    let bytes = core::mem::size_of::<Service<UnavailableApdu, Https<NoRoutes>>>();
    println!("eSIM Service<UnavailableApdu, Https<NoRoutes>>: {bytes} bytes (64-bit host)");
    assert!(bytes <= 64 * 1024);
    // HTTP tasks own heap buffers/futures separately; this bound deliberately
    // does not pretend to include their TLS certificate/record allocations.
}
