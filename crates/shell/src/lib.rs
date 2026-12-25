//! Trusted developer console and small volatile note/message services.
//! This console is an administrator interface, not an application syscall ABI.
#![no_std]
#![forbid(unsafe_code)]

use core::fmt::{self, Write};
use gen_policy::{APP_COUNT, App, DataClass, Mode, Policy, RESOURCE_COUNT, Reason, Resource, Rule};

mod native_publications;
mod publications;

pub const LINE_CAPACITY: usize = 192;
pub const NOTE_CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Previous,
    Next,
    NextApp,
    Once,
    Foreground,
    Always,
    Deny,
    Kill,
    Lock,
    Try,
    Emergency,
    Run,
}
pub const HELP: &str = "\
help | status | audit | run (EL0 application)\n\
app atlas|capture|notes | foreground atlas|capture|notes|none\n\
select <resource> | next | prev\n\
allow once|foreground|always <seconds:1..86400> | deny\n\
kill on|off | lock | unlock | panic | try\n\
note <text:1..128 ASCII bytes> | read | inbox\n\
share-grant <recipient> text|photo|location|contact <seconds>\n\
share-revoke <recipient> text|photo|location|contact\n\
share-send <recipient>   (sends the current note as TEXT)\n\
Resources: gps-approx gps camera-front camera micro wifi cellular\n\
bluetooth contacts files-read files-write clipboard-read clipboard-write\n\
share motion usb\n\
DEVELOPMENT CONSOLE: trusted, unauthenticated. All data is volatile.\n";

#[derive(Debug, Eq, PartialEq)]
pub enum Command<'a> {
    Help,
    Status,
    Audit,
    Run,
    App(App),
    Foreground(Option<App>),
    Select(Resource),
    Next,
    Previous,
    Allow(Mode, u64),
    Deny,
    Kill(bool),
    Lock(bool),
    Panic,
    Try,
    Note(&'a str),
    Read,
    Inbox,
    ShareGrant(App, DataClass, u64),
    ShareRevoke(App, DataClass),
    ShareSend(App),
}

#[derive(Debug, Eq, PartialEq)]
pub enum ParseError {
    UnknownCommand,
    Arguments,
    Duration,
    InvalidText,
}

fn duration(value: Option<&str>) -> Result<u64, ParseError> {
    let value = value.ok_or(ParseError::Arguments)?;
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseError::Duration);
    }
    let seconds = value.parse::<u64>().map_err(|_| ParseError::Duration)?;
    if !(1..=86400).contains(&seconds) {
        return Err(ParseError::Duration);
    }
    Ok(seconds)
}

pub fn parse(line: &str) -> Result<Command<'_>, ParseError> {
    if !line.is_ascii() || line.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(ParseError::InvalidText);
    }
    let line = line.trim();
    if let Some(note) = line.strip_prefix("note ") {
        if note.is_empty() || note.len() > NOTE_CAPACITY {
            return Err(ParseError::InvalidText);
        }
        return Ok(Command::Note(note));
    }
    let mut args = line.split_ascii_whitespace();
    let command = match args.next().ok_or(ParseError::UnknownCommand)? {
        "help" => Command::Help,
        "status" => Command::Status,
        "audit" => Command::Audit,
        "run" => Command::Run,
        "next" => Command::Next,
        "prev" => Command::Previous,
        "app" => Command::App(
            args.next()
                .and_then(App::parse)
                .ok_or(ParseError::Arguments)?,
        ),
        "foreground" => Command::Foreground(match args.next() {
            Some("none") => None,
            Some(value) => Some(App::parse(value).ok_or(ParseError::Arguments)?),
            None => return Err(ParseError::Arguments),
        }),
        "select" => Command::Select(
            args.next()
                .and_then(Resource::parse)
                .ok_or(ParseError::Arguments)?,
        ),
        "allow" => {
            let mode = match args.next() {
                Some("once") => Mode::Once,
                Some("foreground") => Mode::Foreground,
                Some("always") => Mode::Always,
                _ => return Err(ParseError::Arguments),
            };
            Command::Allow(mode, duration(args.next())?)
        }
        "deny" => Command::Deny,
        "kill" => Command::Kill(match args.next() {
            Some("on") => true,
            Some("off") => false,
            _ => return Err(ParseError::Arguments),
        }),
        "lock" => Command::Lock(true),
        "unlock" => Command::Lock(false),
        "panic" => Command::Panic,
        "try" => Command::Try,
        "read" => Command::Read,
        "inbox" => Command::Inbox,
        "share-grant" | "share-revoke" => {
            let recipient = args
                .next()
                .and_then(App::parse)
                .ok_or(ParseError::Arguments)?;
            let class = args
                .next()
                .and_then(DataClass::parse)
                .ok_or(ParseError::Arguments)?;
            if line.starts_with("share-grant") {
                Command::ShareGrant(recipient, class, duration(args.next())?)
            } else {
                Command::ShareRevoke(recipient, class)
            }
        }
        "share-send" => Command::ShareSend(
            args.next()
                .and_then(App::parse)
                .ok_or(ParseError::Arguments)?,
        ),
        _ => return Err(ParseError::UnknownCommand),
    };
    if args.next().is_some() {
        return Err(ParseError::Arguments);
    }
    Ok(command)
}

pub enum LineEvent<'a> {
    Pending,
    Ready(&'a str),
    Rejected,
}

pub struct LineBuffer {
    bytes: [u8; LINE_CAPACITY],
    len: usize,
    rejected: bool,
}
impl Default for LineBuffer {
    fn default() -> Self {
        Self::new()
    }
}
impl LineBuffer {
    pub const fn new() -> Self {
        Self {
            bytes: [0; LINE_CAPACITY],
            len: 0,
            rejected: false,
        }
    }
    pub fn feed(&mut self, byte: u8) -> LineEvent<'_> {
        match byte {
            b'\r' | b'\n' => {
                let len = self.len;
                self.len = 0;
                if self.rejected {
                    self.rejected = false;
                    return LineEvent::Rejected;
                }
                if len == 0 {
                    return LineEvent::Pending;
                }
                match core::str::from_utf8(&self.bytes[..len]) {
                    Ok(line) => LineEvent::Ready(line),
                    Err(_) => LineEvent::Rejected,
                }
            }
            8 | 127 if !self.rejected => {
                self.len = self.len.saturating_sub(1);
                LineEvent::Pending
            }
            32..=126 if !self.rejected => {
                if self.len == LINE_CAPACITY {
                    self.rejected = true;
                } else {
                    self.bytes[self.len] = byte;
                    self.len += 1;
                }
                LineEvent::Pending
            }
            _ => {
                self.rejected = true;
                LineEvent::Pending
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Note {
    bytes: [u8; NOTE_CAPACITY],
    len: usize,
}
impl Note {
    const EMPTY: Self = Self {
        bytes: [0; NOTE_CAPACITY],
        len: 0,
    };
    fn set(&mut self, text: &str) {
        self.bytes.fill(0);
        self.bytes[..text.len()].copy_from_slice(text.as_bytes());
        self.len = text.len();
    }
}

#[derive(Clone, Copy)]
struct Message {
    sender: App,
    note: Note,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceError {
    Denied(Reason),
    InvalidText,
    BufferSmall,
    NoNote,
    InboxFull,
}
impl From<Reason> for ServiceError {
    fn from(reason: Reason) -> Self {
        Self::Denied(reason)
    }
}

#[derive(Clone)]
pub struct Shell {
    native_publications: native_publications::Publications,
    publications: gen_desktop::data::Broker,
    applications: gen_apps::ApplicationManager,
    app: App,
    selected: Resource,
    notes: [Note; APP_COUNT],
    inboxes: [Option<Message>; APP_COUNT],
    last: &'static str,
}
impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}
impl Shell {
    pub fn key(&mut self, key: Key, now: u64, out: &mut impl Write) -> fmt::Result {
        let command = match key {
            Key::Previous => "prev",
            Key::Next => "next",
            Key::NextApp => match self.app {
                App::Atlas => "app capture",
                App::Capture => "app notes",
                App::Notes => "app atlas",
                _ => "app atlas",
            },
            Key::Once => "allow once 60",
            Key::Foreground => "allow foreground 60",
            Key::Always => "allow always 60",
            Key::Deny => "deny",
            Key::Kill => {
                if self.applications.policy().killed(self.selected) {
                    "kill off"
                } else {
                    "kill on"
                }
            }
            Key::Lock => {
                if self.applications.policy().locked() {
                    "unlock"
                } else {
                    "lock"
                }
            }
            Key::Try => "try",
            Key::Emergency => "panic",
            Key::Run => "run",
        };
        writeln!(out, "KEY: {command}")?;
        self.execute(command, now, out)
    }
    pub fn new() -> Self {
        let mut applications = gen_apps::ApplicationManager::new();
        // The trusted shell is the only source of foreground identity.
        let _ = applications
            .trusted_policy_mut()
            .set_foreground(Some(App::Atlas), 0);
        Self {
            publications: gen_desktop::data::Broker::new(),
            native_publications: native_publications::Publications::new(),
            applications,
            app: App::Atlas,
            selected: Resource::LocationPrecise,
            notes: [Note::EMPTY; APP_COUNT],
            inboxes: [None; APP_COUNT],
            last: "SESSION VERROUILLEE",
        }
    }
    pub const fn applications(&self) -> &gen_apps::ApplicationManager {
        &self.applications
    }
    pub fn trusted_applications_mut(&mut self) -> &mut gen_apps::ApplicationManager {
        &mut self.applications
    }
    pub fn clear_private_session(&mut self) {
        use zeroize::Zeroize;
        for note in &mut self.notes {
            note.bytes.zeroize();
            note.len = 0;
        }
        for message in self.inboxes.iter_mut().flatten() {
            message.note.bytes.zeroize();
            message.note.len = 0;
        }
        self.inboxes.fill(None);
        self.publications.revoke_private();
        self.native_publications.clear(None);
    }
    pub const fn policy(&self) -> &Policy {
        self.applications.policy()
    }
    pub const fn app(&self) -> App {
        self.app
    }
    pub const fn selected(&self) -> Resource {
        self.selected
    }
    pub const fn last(&self) -> &'static str {
        self.last
    }
    fn report(&mut self, result: Result<(), Reason>, out: &mut impl Write) -> fmt::Result {
        match result {
            Ok(()) => {
                self.last = "REGLAGE APPLIQUE";
                writeln!(out, "OK")
            }
            Err(reason) => {
                self.last = "ACCES REFUSE";
                writeln!(out, "DENIED: {reason:?}")
            }
        }
    }
    /// The caller identity comes from the trusted supervisor, never from an
    /// application's syscall arguments. All service paths use this same gate.
    pub fn access_for(&mut self, caller: App, resource: Resource, now: u64) -> Result<(), Reason> {
        let lease = self
            .applications
            .trusted_policy_mut()
            .open(caller, resource, now)?;
        self.applications
            .trusted_policy_mut()
            .authorize(caller, &lease, now)
    }
    pub fn write_note(&mut self, caller: App, text: &str, now: u64) -> Result<(), ServiceError> {
        if text.is_empty()
            || text.len() > NOTE_CAPACITY
            || !text.is_ascii()
            || text.bytes().any(|b| b.is_ascii_control())
        {
            return Err(ServiceError::InvalidText);
        }
        self.access_for(caller, Resource::FilesWrite, now)?;
        self.notes[caller.index()].set(text);
        self.publish_notes(caller, now);
        self.last = "NOTE ENREGISTREE EN RAM";
        Ok(())
    }
    pub fn read_note(
        &mut self,
        caller: App,
        out: &mut [u8],
        now: u64,
    ) -> Result<usize, ServiceError> {
        let lease =
            self.applications
                .trusted_policy_mut()
                .open(caller, Resource::FilesRead, now)?;
        if out.len() < self.notes[caller.index()].len {
            return Err(ServiceError::BufferSmall);
        }
        self.applications
            .trusted_policy_mut()
            .authorize(caller, &lease, now)?;
        let note = &self.notes[caller.index()];
        out[..note.len].copy_from_slice(&note.bytes[..note.len]);
        Ok(note.len)
    }
    pub fn read_inbox(
        &mut self,
        caller: App,
        out: &mut [u8],
        now: u64,
    ) -> Result<Option<(App, usize)>, ServiceError> {
        let lease =
            self.applications
                .trusted_policy_mut()
                .open(caller, Resource::FilesRead, now)?;
        if self.inboxes[caller.index()].is_some_and(|m| m.note.len > out.len()) {
            return Err(ServiceError::BufferSmall);
        }
        self.applications
            .trusted_policy_mut()
            .authorize(caller, &lease, now)?;
        let Some(message) = self.inboxes[caller.index()].take() else {
            return Ok(None);
        };
        out[..message.note.len].copy_from_slice(&message.note.bytes[..message.note.len]);
        self.last = "MESSAGE RECU";
        Ok(Some((message.sender, message.note.len)))
    }
    pub fn send_note(&mut self, caller: App, recipient: App, now: u64) -> Result<(), ServiceError> {
        let read = self
            .applications
            .trusted_policy_mut()
            .open(caller, Resource::FilesRead, now)?;
        let share = self.applications.trusted_policy_mut().open_share(
            caller,
            recipient,
            DataClass::Text,
            now,
        )?;
        if self.notes[caller.index()].len == 0 {
            return Err(ServiceError::NoNote);
        }
        // Mailbox state is visible only to an authorized sender. Capacity
        // failure leaves both one-shot budgets untouched.
        if self.inboxes[recipient.index()].is_some() {
            return Err(ServiceError::InboxFull);
        }
        self.applications
            .trusted_policy_mut()
            .authorize(caller, &read, now)?;
        self.applications.trusted_policy_mut().authorize_share(
            caller,
            &share,
            recipient,
            DataClass::Text,
            now,
        )?;
        self.inboxes[recipient.index()] = Some(Message {
            sender: caller,
            note: self.notes[caller.index()],
        });
        self.last = "PARTAGE AUTORISE / TEXTE";
        Ok(())
    }
    pub fn execution_finished(&mut self, code: Option<i64>) {
        self.last = match code {
            Some(-13) => "APPLICATION : ACCES REFUSE",
            Some(-19) => "APPLICATION : PILOTE ABSENT",
            Some(value) if value < 0 => "APPLICATION : ERREUR DE SERVICE",
            Some(_) => "APPLICATION EL0 TERMINEE",
            None => "APPLICATION EL0 INTERROMPUE",
        };
    }
    fn service_error(&mut self, error: ServiceError, out: &mut impl Write) -> fmt::Result {
        match error {
            ServiceError::Denied(reason) => self.report(Err(reason), out),
            ServiceError::NoNote => writeln!(out, "ERROR: no note to send"),
            ServiceError::InboxFull => writeln!(out, "ERROR: recipient inbox full"),
            other => writeln!(out, "ERROR: {other:?}"),
        }
    }
    pub fn execute(&mut self, line: &str, now: u64, out: &mut impl Write) -> fmt::Result {
        let command = match parse(line) {
            Ok(command) => command,
            Err(error) => {
                self.last = "COMMANDE INVALIDE";
                return writeln!(out, "ERROR: {error:?}; type help");
            }
        };
        self.execute_command(command, now, out)
    }
    /// Trusted supervisor entry point for typed UI intents. This is never part
    /// of the EL0 syscall ABI, and does not accept application-supplied commands.
    pub fn execute_command(
        &mut self,
        command: Command<'_>,
        now: u64,
        out: &mut impl Write,
    ) -> fmt::Result {
        match command {
            Command::Help => out.write_str(HELP),
            Command::Run => writeln!(
                out,
                "UNAVAILABLE: EL0 execution requires the bare-metal kernel"
            ),
            Command::Status => {
                writeln!(
                    out,
                    "GEN OS / development / uptime={now}s / locked={} / faulted={}",
                    self.applications.policy().locked(),
                    self.applications.policy().faulted()
                )?;
                writeln!(
                    out,
                    "app={} foreground={:?} selected={}",
                    self.app.name(),
                    self.applications.policy().foreground(),
                    self.selected.key()
                )?;
                for resource in Resource::ALL {
                    writeln!(
                        out,
                        "{}: {:?}, kill={}, blocked={:?}",
                        resource.key(),
                        self.applications.policy().rule(self.app, resource),
                        self.applications.policy().killed(resource),
                        self.applications
                            .policy()
                            .blocked_reason(self.app, resource, now)
                    )?;
                }
                writeln!(out, "No physical sensor drivers. Notes/inboxes: RAM only.")
            }
            Command::Audit => {
                let log = self.applications.policy().audit();
                writeln!(
                    out,
                    "AUDIT retained={} overwritten={}",
                    log.len(),
                    log.overwritten()
                )?;
                for index in (0..log.len()).rev() {
                    if let Some(event) = log.newest(index) {
                        writeln!(out, "{event:?}")?;
                    }
                }
                Ok(())
            }
            Command::App(app) => {
                let result = self
                    .applications
                    .trusted_policy_mut()
                    .set_foreground(Some(app), now);
                if result.is_ok() {
                    self.app = app;
                }
                self.report(result, out)
            }
            Command::Foreground(app) => {
                let result = self
                    .applications
                    .trusted_policy_mut()
                    .set_foreground(app, now);
                self.report(result, out)
            }
            Command::Select(resource) => {
                self.selected = resource;
                writeln!(out, "SELECTED: {}", resource.key())
            }
            Command::Next | Command::Previous => {
                let step = if command == Command::Next {
                    1
                } else {
                    RESOURCE_COUNT - 1
                };
                self.selected = Resource::ALL[(self.selected.index() + step) % RESOURCE_COUNT];
                writeln!(out, "SELECTED: {}", self.selected.key())
            }
            Command::Allow(mode, seconds) => {
                let result = match now.checked_add(seconds) {
                    Some(deadline) => self.applications.trusted_policy_mut().set_rule(
                        self.app,
                        self.selected,
                        Rule::new(mode, Some(deadline)),
                        now,
                    ),
                    None => Err(Reason::InvalidExpiry),
                };
                self.report(result, out)
            }
            Command::Deny => {
                let result = self.applications.trusted_policy_mut().set_rule(
                    self.app,
                    self.selected,
                    Rule::DENY,
                    now,
                );
                self.report(result, out)
            }
            Command::Kill(killed) => {
                let result =
                    self.applications
                        .trusted_policy_mut()
                        .set_kill(self.selected, killed, now);
                self.report(result, out)
            }
            Command::Lock(locked) => {
                let result = self
                    .applications
                    .trusted_policy_mut()
                    .set_locked(locked, now);
                self.report(result, out)
            }
            Command::Panic => {
                let result = self.applications.trusted_policy_mut().emergency_stop(now);
                self.notes.fill(Note::EMPTY);
                self.inboxes.fill(None);
                self.publications.revoke_private();
                self.report(result, out)?;
                self.last = "ARRET GLOBAL ACTIVE";
                writeln!(
                    out,
                    "STOP: grants revoked, all kill switches on, volatile notes cleared"
                )
            }
            Command::Try => {
                // Exercise the same access gate a driver will use, but do not invent sensor data.
                match self.access_for(self.app, self.selected, now) {
                    Err(reason) => self.report(Err(reason), out),
                    Ok(()) => {
                        self.last = "REGLE OK / PILOTE ABSENT";
                        writeln!(
                            out,
                            "UNAVAILABLE: authorization passed; no driver for {}",
                            self.selected.key()
                        )
                    }
                }
            }
            Command::Note(text) => match self.write_note(self.app, text, now) {
                Err(error) => self.service_error(error, out),
                Ok(()) => {
                    writeln!(out, "NOTE STORED: {} bytes (volatile)", text.len())
                }
            },
            Command::Read => {
                let mut buffer = [0; NOTE_CAPACITY];
                match self.read_note(self.app, &mut buffer, now) {
                    Err(error) => self.service_error(error, out),
                    Ok(len) => writeln!(
                        out,
                        "NOTE: {}",
                        core::str::from_utf8(&buffer[..len]).unwrap_or("")
                    ),
                }
            }
            Command::Inbox => {
                let mut buffer = [0; NOTE_CAPACITY];
                match self.read_inbox(self.app, &mut buffer, now) {
                    Err(error) => self.service_error(error, out),
                    Ok(Some((sender, len))) => writeln!(
                        out,
                        "INBOX from {}: {}",
                        sender.name(),
                        core::str::from_utf8(&buffer[..len]).unwrap_or("")
                    ),
                    Ok(None) => writeln!(out, "INBOX EMPTY"),
                }
            }
            Command::ShareGrant(recipient, class, seconds) => {
                let result = match now.checked_add(seconds) {
                    Some(deadline) => self
                        .applications
                        .trusted_policy_mut()
                        .grant_share(self.app, recipient, class, deadline, now),
                    None => Err(Reason::InvalidExpiry),
                };
                self.report(result, out)
            }
            Command::ShareRevoke(recipient, class) => {
                let result = self
                    .applications
                    .trusted_policy_mut()
                    .revoke_share(self.app, recipient, class, now);
                self.report(result, out)
            }
            Command::ShareSend(recipient) => match self.send_note(self.app, recipient, now) {
                Err(error) => self.service_error(error, out),
                Ok(()) => writeln!(out, "DELIVERED: TEXT to {} (volatile)", recipient.name()),
            },
        }
    }
}
