//! Synthetic wire fixtures; no socket, real account or production credential.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use base64ct::{Base64, Encoding};
use core::task::Poll;
use gen_app_contract::Text;
use gen_project_connectors::transport::{Credentials, Driver, Port, Result};
use gen_studio::{
    Authentication, Binding, Connection, Id, Method, Request, RequestKind, Transport, Value,
};
use std::{cell::RefCell, rc::Rc};
use zeroize::Zeroizing;
struct Peer {
    sent: Rc<RefCell<Zeroizing<Vec<u8>>>>,
    read: bool,
}
impl Port for Peer {
    fn poll_open(&mut self) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_read(&mut self, out: &mut [u8]) -> Poll<Result<usize>> {
        if self.read {
            return Poll::Pending;
        }
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        out[..response.len()].copy_from_slice(response);
        self.read = true;
        Poll::Ready(Ok(response.len()))
    }
    fn poll_write(&mut self, bytes: &[u8]) -> Poll<Result<usize>> {
        self.sent.borrow_mut().extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn close(&mut self) {}
    fn encrypted(&self) -> bool {
        true
    }
    fn binding(&self) -> (&str, u16) {
        ("industrial.example", 443)
    }
}
#[test]
fn maximal_basic_and_bearer_post_bytes_have_no_constructor_reallocation() {
    for basic in [false, true] {
        let username = Zeroizing::new("u".repeat(253));
        let secret = Zeroizing::new("p".repeat(1024));
        let expected_auth = Zeroizing::new(if basic {
            let pair = Zeroizing::new(format!("{}:{}", username.as_str(), secret.as_str()));
            format!(
                "Authorization: Basic {}\r\n",
                Base64::encode_string(pair.as_bytes())
            )
        } else {
            format!("Authorization: Bearer {}\r\n", secret.as_str())
        });
        let mut connection = Connection {
            id: Id(1),
            provider: Id(1),
            name: Text::literal("Synthetic TLS"),
            transport: Transport::Http,
            host: Text::literal("industrial.example"),
            port: 443,
            tls: true,
            allow_cleartext: false,
            authentication: Authentication::None,
        };
        connection.authentication = if basic {
            Authentication::Basic(7)
        } else {
            Authentication::Bearer(7)
        };
        let credentials = if basic {
            Credentials::Basic {
                slot: 7,
                username,
                password: secret,
            }
        } else {
            Credentials::Bearer {
                slot: 7,
                token: secret,
            }
        };
        let request = Request {
            id: Id(1),
            connection: Id(1),
            kind: RequestKind::Http {
                method: Method::Post,
                path: Text::literal("/fixture"),
            },
            input: Binding::Constant(Value::Null),
            output: None,
            timeout_ms: 60000,
        };
        let sent = Rc::new(RefCell::new(Zeroizing::new(Vec::with_capacity(20 * 1024))));
        let peer = Peer {
            sent: sent.clone(),
            read: false,
        };
        let mut seed = [7; 32];
        let (driver, counts) = allocations::measure(|| {
            Driver::new(
                &connection,
                &request,
                &Value::Integer(42),
                credentials,
                0,
                peer,
                &mut seed,
            )
        });
        assert_eq!(
            counts.reallocations, 0,
            "private data may enter only preallocated buffers"
        );
        let mut driver = driver.unwrap();
        assert_eq!(seed, [0; 32]);
        let mut complete = false;
        for now in 0..20 {
            if let Poll::Ready(result) = driver.poll(now) {
                assert!(result.is_ok());
                complete = true;
                break;
            }
        }
        assert!(complete);
        let expected = Zeroizing::new(format!(
            "POST /fixture HTTP/1.1\r\nHost: industrial.example:443\r\nAccept: application/json, */*\r\nAccept-Encoding: identity\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: 2\r\n{}\r\n42",
            expected_auth.as_str()
        ));
        assert!(
            sent.borrow().as_slice() == expected.as_bytes(),
            "authenticated POST bytes changed"
        );
        eprintln!("credential constructor basic={basic} counts={counts:?}");
    }
}
