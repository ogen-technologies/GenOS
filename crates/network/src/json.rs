//! Bounded private JSON jobs on the existing admitted HTTP/TLS stream owner.
//! No retries, redirects or parser are hidden here. Callers authorize the exact
//! endpoint before constructing the job, and drop it on authority loss.
use crate::{Connection, Error, http_stream};
use alloc::vec::Vec;
use gen_hal::services::NetworkDevice;
use zeroize::{Zeroize, Zeroizing};

pub const MAX_BYTES: usize = 16 * 1024;
pub const MAX_REQUEST_BYTES: usize = 128 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
pub struct Endpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    pub path: &'a str,
    pub root: &'a [u8],
    pub utc: u64,
    pub method: http_stream::Method,
    pub bearer: Option<&'a str>,
    pub max_response_bytes: usize,
}

/// One upload chunk and one download chunk are advanced per outer poll. TLS
/// handshake allocation/progression retains the existing service-owned limits.
pub struct Job {
    task: http_stream::Task,
    upload: Zeroizing<Vec<u8>>,
    uploaded: usize,
    response: Zeroizing<Vec<u8>>,
    finished: bool,
    maximum: usize,
}
impl Job {
    pub fn tls<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: Endpoint<'_>,
        body: Zeroizing<Vec<u8>>,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        Self::tls_context(connection, endpoint, None, body, seed)
    }
    pub fn tls_application<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: Endpoint<'_>,
        context: crate::http::BrowserContext<'_>,
        body: Zeroizing<Vec<u8>>,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        Self::tls_context(connection, endpoint, Some(context), body, seed)
    }
    fn tls_context<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: Endpoint<'_>,
        context: Option<crate::http::BrowserContext<'_>>,
        body: Zeroizing<Vec<u8>>,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        if body.len() > MAX_REQUEST_BYTES
            || endpoint.max_response_bytes == 0
            || endpoint.max_response_bytes > MAX_RESPONSE_BYTES
        {
            seed.zeroize();
            return Err(Error::Capacity);
        }
        let request = http_stream::Request {
            method: endpoint.method,
            host: endpoint.host,
            port: (endpoint.port != 443).then_some(endpoint.port),
            admin_protocol: None,
            bearer: endpoint.bearer,
            path: endpoint.path,
            content_type: "application/json",
            body_bytes: body.len() as u64,
            max_response_bytes: endpoint.max_response_bytes as u64,
        };
        let task = match context {
            Some(context) => http_stream::Task::tls_application(
                connection,
                request,
                context,
                endpoint.root,
                endpoint.utc,
                seed,
            )?,
            None => http_stream::Task::tls(connection, request, endpoint.root, endpoint.utc, seed)?,
        };
        Self::new(task, body, endpoint.max_response_bytes)
    }
    fn new(
        task: http_stream::Task,
        upload: Zeroizing<Vec<u8>>,
        maximum: usize,
    ) -> Result<Self, Error> {
        let mut response = Zeroizing::new(Vec::new());
        response
            .try_reserve_exact(maximum)
            .map_err(|_| Error::Capacity)?;
        Ok(Self {
            task,
            upload,
            uploaded: 0,
            response,
            finished: false,
            maximum,
        })
    }
    pub fn poll(&mut self) -> Option<Result<Zeroizing<Vec<u8>>, Error>> {
        if self.finished {
            return Some(Err(Error::Closed));
        }
        let result = self.progress();
        match result {
            Ok(true) => {
                self.finished = true;
                self.task.cancel();
                self.upload.zeroize();
                Some(Ok(core::mem::take(&mut self.response)))
            }
            Ok(false) => None,
            Err(error) => {
                self.cancel();
                Some(Err(error))
            }
        }
    }
    fn progress(&mut self) -> Result<bool, Error> {
        if self.uploaded < self.upload.len() {
            let end = (self.uploaded + http_stream::CHUNK_BYTES).min(self.upload.len());
            match self.task.provide_body(&self.upload[self.uploaded..end]) {
                Ok(()) => {
                    self.upload[self.uploaded..end].zeroize();
                    self.uploaded = end;
                }
                Err(Error::Capacity) => {}
                Err(error) => return Err(error),
            }
        }
        if let Some(Err(error)) = self.task.poll() {
            return Err(error);
        }
        if let Some(head) = self.task.head()
            && (!(200..=299).contains(&head.status)
                || head.body_bytes > self.maximum as u64
                || head.content_type().split(';').next().map(str::trim) != Some("application/json"))
        {
            return Err(Error::Protocol);
        }
        let mut chunk = Zeroizing::new([0; http_stream::CHUNK_BYTES]);
        match self.task.read_response(&mut *chunk)? {
            Some(0) => Ok(self.task.result().is_some()),
            Some(length) => {
                if self.response.len() + length > self.maximum {
                    return Err(Error::Capacity);
                }
                self.response.extend_from_slice(&chunk[..length]);
                Ok(false)
            }
            None => Ok(false),
        }
    }
    pub fn cancel(&mut self) {
        self.task.cancel();
        self.upload.zeroize();
        self.uploaded = 0;
        self.response.zeroize();
        self.finished = true;
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, rc::Rc, vec};
    use core::cell::RefCell;

    fn job(
        upload: &[u8],
        response: &[u8],
        status: u16,
        content: &str,
        maximum: usize,
    ) -> (Job, Rc<RefCell<Vec<u8>>>) {
        let bytes = format!(
            "HTTP/1.1 {status} Result\r\nContent-Type: {content}\r\nContent-Length: {}\r\n\r\n",
            response.len()
        );
        let head = http_stream::parse_head(bytes.as_bytes(), MAX_RESPONSE_BYTES as u64).unwrap();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let task = http_stream::Task::json_fixture(
            upload.len() as u64,
            head,
            response.to_vec(),
            sent.clone(),
        );
        (
            Job::new(task, Zeroizing::new(upload.to_vec()), maximum).unwrap(),
            sent,
        )
    }
    #[test]
    fn chunked_progress_keeps_upload_exact_and_waits_for_complete_response() {
        let upload = vec![0x51; 3 * http_stream::CHUNK_BYTES + 17];
        let response = vec![0x63; 4 * http_stream::CHUNK_BYTES];
        let (mut job, sent) = job(
            &upload,
            &response,
            200,
            "application/json; charset=utf-8",
            MAX_BYTES,
        );
        let mut polls = 0;
        let result = loop {
            polls += 1;
            assert!(polls < 30);
            let before = sent.borrow().len();
            let result = job.poll();
            assert!(sent.borrow().len() - before <= http_stream::CHUNK_BYTES);
            if let Some(result) = result {
                break result.unwrap();
            }
        };
        assert_eq!(&*sent.borrow(), &upload);
        assert_eq!(&*result, &response);
        assert!(job.upload.is_empty());
        assert!(job.response.is_empty());
        assert!(matches!(job.poll(), Some(Err(Error::Closed))));
    }
    #[test]
    fn cancellation_erases_staging_and_never_resumes_or_replays_the_post() {
        let upload = vec![0xa7; MAX_BYTES];
        let (mut job, sent) = job(&upload, b"{}", 200, "application/json", MAX_BYTES);
        assert!(job.poll().is_none());
        let before = sent.borrow().len();
        assert_eq!(before, http_stream::CHUNK_BYTES);
        job.cancel();
        assert!(job.upload.is_empty());
        assert!(job.response.is_empty());
        assert!(matches!(job.poll(), Some(Err(Error::Closed))));
        assert_eq!(sent.borrow().len(), before);
    }
    #[test]
    fn redirect_error_wrong_type_and_over_budget_never_publish_a_body() {
        for (status, content, maximum) in [
            (302, "application/json", MAX_BYTES),
            (403, "application/json", MAX_BYTES),
            (200, "text/html", MAX_BYTES),
            (200, "application/json", 1),
        ] {
            let (mut job, _) = job(b"", b"{}", status, content, maximum);
            assert!(matches!(job.poll(), Some(Err(Error::Protocol))));
            assert!(job.response.is_empty());
        }
    }
}
