//! Read-only, supervisor-built review. No credential, body, policy grant or
//! executable request is serialized into this presentation contract.
use crate::{AppError, AppId, Text};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Http,
    WebSocket,
    Mqtt311,
    Mqtt5,
    Tcp,
    ModbusTcp,
}
impl Transport {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::WebSocket => "WebSocket",
            Self::Mqtt311 => "MQTT 3.1.1",
            Self::Mqtt5 => "MQTT 5",
            Self::Tcp => "TCP",
            Self::ModbusTcp => "Modbus TCP",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Review {
    pub token: u64,
    pub epoch: u64,
    pub app: AppId,
    pub project_revision: u64,
    pub request_id: u64,
    pub host: Text<253>,
    pub port: u16,
    pub transport: Transport,
    pub tls: bool,
    pub operation: Text<96>,
    pub input_summary: Text<96>,
}
impl Review {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.token == 0
            || self.epoch == 0
            || self.project_revision == 0
            || self.request_id == 0
            || self.port == 0
            || self.host.is_empty()
            || self
                .host
                .as_str()
                .bytes()
                .any(|b| !b.is_ascii_alphanumeric() && !b".:-[]".contains(&b))
            || self.operation.is_empty()
            || self.input_summary.is_empty()
            || Text::<96>::new(self.operation.as_str()).is_err()
            || Text::<96>::new(self.input_summary.as_str()).is_err()
        {
            return Err(AppError::Invalid);
        }
        Ok(())
    }
    pub fn clear(&mut self) {
        self.host.clear();
        self.operation.clear();
        self.input_summary.clear();
        self.app = AppId([0; 32]);
        self.token = 0;
        self.epoch = 0;
        self.project_revision = 0;
        self.request_id = 0;
        self.port = 0;
    }
}
impl Drop for Review {
    fn drop(&mut self) {
        self.clear();
    }
}
