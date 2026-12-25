//! Local communication projection. No transport or raw private store crosses UI.
use crate::{AppError, AppId, Text};
use zeroize::Zeroize;

mod history;
mod mms;
pub use history::*;
pub use mms::*;
pub const CONTACTS: usize = 8;
/// Presentation only: these routes contain no draft or private record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallFilter {
    All,
    Missed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallsPage {
    Dialer,
    History(CallFilter),
    Voicemail,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Contacts,
    Contact(ContactId),
    ManageContacts,
    Messages,
    ComposeMessage,
    Conversation { anchor: u64 },
    Calls(CallsPage),
    HistoryEntry { filter: HistoryFilter, id: u64 },
}
impl Route {
    pub const fn tab(self) -> Tab {
        match self {
            Self::Contacts | Self::Contact(_) | Self::ManageContacts => Tab::Contacts,
            Self::Messages | Self::ComposeMessage | Self::Conversation { .. } => Tab::Messages,
            Self::Calls(_) => Tab::Calls,
            Self::HistoryEntry { filter, .. } => match filter {
                HistoryFilter::Messages => Tab::Messages,
                HistoryFilter::Calls(_) => Tab::Calls,
            },
        }
    }
    pub const fn owner(self) -> Option<Tab> {
        match self {
            Self::ManageContacts => Some(Tab::Contacts),
            Self::ComposeMessage => Some(Tab::Messages),
            Self::Calls(CallsPage::Dialer) => Some(Tab::Calls),
            _ => None,
        }
    }
    pub const fn root(tab: Tab) -> Self {
        match tab {
            Tab::Contacts => Self::Contacts,
            Tab::Messages => Self::Messages,
            Tab::Calls => Self::Calls(CallsPage::Dialer),
        }
    }
    pub const fn native(tab: Tab) -> Self {
        match tab {
            Tab::Contacts => Self::ManageContacts,
            Tab::Messages => Self::ComposeMessage,
            Tab::Calls => Self::Calls(CallsPage::Dialer),
        }
    }
}
/// Stable local identifier, never an array index or a caller-supplied number.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContactId(u64);
impl ContactId {
    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComposeTarget {
    Phone,
    Message,
}
impl ComposeTarget {
    pub const fn application(self) -> AppId {
        match self {
            Self::Phone => AppId::Phone,
            Self::Message => AppId::Messages,
        }
    }
}
/// A service-resolved destination. Preparing never starts a transport action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedContact {
    pub id: ContactId,
    pub target: ComposeTarget,
    pub number: Text<32>,
}
impl PreparedContact {
    pub fn from_record(
        record: &crate::local_data::Record,
        id: ContactId,
        target: ComposeTarget,
    ) -> Result<Self, AppError> {
        let index = record
            .ids
            .iter()
            .position(|value| *value == id.get())
            .ok_or(AppError::NotFound)?;
        if record.contacts[index][0].is_empty() {
            return Err(AppError::NotFound);
        }
        let number = record.contacts[index][1].as_str();
        if !number.bytes().any(|b| b.is_ascii_digit())
            || !number
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+*# ()-".contains(&b))
        {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            id,
            target,
            number: Text::new(number)?,
        })
    }
    pub fn clear(&mut self) {
        self.number.clear();
        self.id.0.zeroize();
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tab {
    Contacts,
    Messages,
    Calls,
}
impl Tab {
    pub const ALL: [Self; 3] = [Self::Contacts, Self::Messages, Self::Calls];
    pub const fn application(self) -> AppId {
        match self {
            Self::Contacts => AppId::Contacts,
            Self::Messages => AppId::Messages,
            Self::Calls => AppId::Phone,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Contacts => "Contacts",
            Self::Messages => "Messages",
            Self::Calls => "Appels",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Contact {
    pub id: u64,
    pub name: Text<96>,
    pub number: Text<96>,
    pub favorite: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    /// Cancel the matching presentation request; never a radio mutation.
    CancelPending {
        generation: u64,
    },
    RetrieveMms {
        id: HistoryId,
        revision: u64,
    },
    ReadMmsPart {
        id: HistoryId,
        revision: u64,
        part: u8,
        offset: u32,
    },
    CloseMmsPart {
        id: HistoryId,
    },
    Refresh,
    History {
        filter: HistoryFilter,
        cursor: Option<HistoryCursor>,
    },
    OpenNotification(crate::notifications::Target),
    OpenConversation {
        anchor: HistoryId,
    },
    OpenHistory {
        id: HistoryId,
        filter: HistoryFilter,
    },
    Favorite {
        id: u64,
        favorite: bool,
    },
    PrepareContact {
        id: ContactId,
        target: ComposeTarget,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub command: Command,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    pub contacts: [Option<Contact>; CONTACTS],
    pub recipient: Text<96>,
    pub draft: Text<96>,
    pub dial: Text<96>,
    pub available: bool,
    pub error: Option<AppError>,
    pub contacts_error: Option<AppError>,
    pub prepared: Option<PreparedContact>,
    pub history: Option<HistoryPage>,
    pub mms: Option<MmsDetail>,
}
impl Projection {
    pub const EMPTY: Self = Self {
        contacts: [None; CONTACTS],
        recipient: Text::EMPTY,
        draft: Text::EMPTY,
        dial: Text::EMPTY,
        available: false,
        error: None,
        contacts_error: None,
        prepared: None,
        history: None,
        mms: None,
    };
    pub fn failed(error: AppError) -> Self {
        let mut projection = Self::EMPTY;
        projection.error = Some(error);
        projection
    }
    /// Typed projection of a validated local record; no store handle or raw
    /// serialized bytes are exposed to presentation code.
    pub fn contacts_from(&mut self, record: &crate::local_data::Record) {
        self.clear_contacts();
        for (i, contact) in record.contacts.iter().enumerate() {
            if !contact[0].is_empty() {
                self.contacts[i] = Some(Contact {
                    id: record.ids[i],
                    name: contact[0],
                    number: contact[1],
                    favorite: record.favorites & (1 << i) != 0,
                });
            }
        }
    }
    fn clear_contacts(&mut self) {
        for contact in self.contacts.iter_mut().flatten() {
            contact.name.clear();
            contact.number.clear();
            contact.id.zeroize();
        }
        self.contacts.fill(None);
    }
    pub fn clear(&mut self) {
        self.clear_contacts();
        self.recipient.clear();
        self.draft.clear();
        self.dial.clear();
        self.available = false;
        self.error = None;
        self.contacts_error = None;
        if let Some(prepared) = self.prepared.as_mut() {
            prepared.clear();
        }
        self.prepared = None;
        self.history = None;
        self.mms = None;
    }
}
impl Drop for Projection {
    fn drop(&mut self) {
        self.clear();
    }
}
