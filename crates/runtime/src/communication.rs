//! Trusted user-owned hub. Fixed built-in owners, not an arbitrary private-read API.
use super::*;
mod mms;
use crate::communication_store::{self as journal, JournalRecord};
use gen_app_contract::{
    communication::{
        CallFilter, Command, HISTORY_ENTRIES, HistoryCursor, HistoryEntry, HistoryFilter,
        HistoryId, HistoryKind, HistoryPage, HistoryState, PreparedContact, Projection,
        TimestampKind,
    },
    local_data::{BYTES, Record},
};

fn history_resource(filter: HistoryFilter) -> Resource {
    match filter {
        HistoryFilter::Messages => Resource::MessagesRead,
        HistoryFilter::Calls(_) => Resource::CallHistory,
    }
}
fn matches_filter(record: &JournalRecord, filter: HistoryFilter) -> bool {
    match filter {
        HistoryFilter::Messages => matches!(
            record.kind,
            journal::Kind::IncomingSms
                | journal::Kind::OutgoingSms
                | journal::Kind::IncomingMms
                | journal::Kind::OutgoingMms
        ),
        HistoryFilter::Calls(filter) => {
            matches!(
                record.kind,
                journal::Kind::IncomingCall | journal::Kind::OutgoingCall
            ) && (filter == CallFilter::All || record.state == journal::State::Missed)
        }
    }
}
fn decode_cursor(
    cursor: HistoryCursor,
    filter: HistoryFilter,
) -> Result<journal::Cursor, AppError> {
    let bytes = cursor.as_bytes();
    if bytes[48..] != filter.code().to_le_bytes() {
        return Err(AppError::Invalid);
    }
    journal::Cursor::from_bytes(&bytes[..48])
}
fn encode_cursor(
    id: journal::JournalId,
    revision: u64,
    filter: HistoryFilter,
) -> Result<Option<HistoryCursor>, AppError> {
    if id.value() == 1 {
        return Ok(None);
    }
    let mut bytes = [0u8; 56];
    bytes[..32].copy_from_slice(&id.to_bytes()[..32]);
    bytes[32..40].copy_from_slice(&revision.to_le_bytes());
    bytes[40..48].copy_from_slice(&id.value().to_le_bytes());
    bytes[48..].copy_from_slice(&filter.code().to_le_bytes());
    journal::Cursor::from_bytes(&bytes[..48])?;
    Ok(Some(
        HistoryCursor::from_service(bytes).ok_or(AppError::Invalid)?,
    ))
}
fn journal_id(id: HistoryId) -> Result<journal::JournalId, AppError> {
    let mut bytes = [0u8; 40];
    bytes[..32].copy_from_slice(&id.scope);
    bytes[32..].copy_from_slice(&id.value.to_le_bytes());
    journal::JournalId::from_bytes(&bytes)
}
/// Paragraph text keeps line breaks. Unsafe directional/formatting controls
/// become spaces, without increasing length or silently truncating a message.
fn paragraph(value: &str) -> Result<Text<512>, AppError> {
    if value.len() > 512 {
        return Err(AppError::Invalid);
    }
    let mut bytes = Zeroizing::new([0u8; 512]);
    let mut length = 0;
    for c in value.chars() {
        let c = if (c.is_control() && c != '\n')
            || matches!(c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')
        {
            ' '
        } else {
            c
        };
        length += c.encode_utf8(&mut bytes[length..]).len();
    }
    Ok(Text::literal(
        core::str::from_utf8(&bytes[..length]).map_err(|_| AppError::Invalid)?,
    ))
}
fn history_state(state: journal::State) -> HistoryState {
    match state {
        journal::State::Intent => HistoryState::Intent,
        journal::State::PendingDownload => HistoryState::PendingDownload,
        journal::State::InFlight => HistoryState::InFlight,
        journal::State::Submitted => HistoryState::Submitted,
        journal::State::Delivered => HistoryState::Delivered,
        journal::State::Failed => HistoryState::Failed,
        journal::State::Unknown => HistoryState::Unknown,
        journal::State::Received => HistoryState::Received,
        journal::State::Ringing => HistoryState::Ringing,
        journal::State::Active => HistoryState::Active,
        journal::State::Ended => HistoryState::Ended,
        journal::State::Missed => HistoryState::Missed,
    }
}

fn history_entry(record: &JournalRecord) -> Result<HistoryEntry, AppError> {
    let mut scope = [0u8; 32];
    scope.copy_from_slice(&record.id.to_bytes()[..32]);
    let partial = if record.kind == journal::Kind::IncomingSms {
        gen_telephony::sms::decode_deliver(&record.tpdu)
            .map_err(|_| AppError::Invalid)?
            .concatenation
            .is_some_and(|header| header.total > 1)
    } else {
        false
    };
    Ok(HistoryEntry {
        id: HistoryId {
            scope,
            value: record.id.value(),
        },
        kind: match record.kind {
            journal::Kind::OutgoingSms => HistoryKind::OutgoingSms,
            journal::Kind::IncomingSms => HistoryKind::IncomingSms,
            journal::Kind::IncomingMms => HistoryKind::IncomingMms,
            journal::Kind::OutgoingMms => HistoryKind::OutgoingMms,
            journal::Kind::OutgoingCall => HistoryKind::OutgoingCall,
            journal::Kind::IncomingCall => HistoryKind::IncomingCall,
        },
        state: history_state(record.state),
        at: record.at,
        timestamp_kind: match record.timestamp_kind {
            journal::TimestampKind::Unknown => TimestampKind::Unknown,
            journal::TimestampKind::Monotonic => TimestampKind::Monotonic,
            journal::TimestampKind::Utc => TimestampKind::Utc,
        },
        subscription: record.subscription,
        number: record.number,
        text: paragraph(record.text.as_str())?,
        partial,
        continuation: None,
    })
}
// A conversation cursor retains 192 bits of the authenticated scope identity,
// plus revision, before and anchor. This is a selector, never an authorization:
// every continuation reconstructs and validates the complete current scope.
fn conversation_cursor(cursor: journal::Cursor, anchor: u64) -> Result<HistoryCursor, AppError> {
    let raw = cursor.to_bytes();
    let mut bytes = [0; 56];
    bytes[..24].copy_from_slice(&raw[..24]);
    bytes[24..40].copy_from_slice(&raw[32..48]);
    bytes[40..48].copy_from_slice(&anchor.to_le_bytes());
    bytes[48] = 4;
    HistoryCursor::from_service(bytes).ok_or(AppError::Invalid)
}
fn history_cursor(
    id: journal::JournalId,
    revision: u64,
    filter: HistoryFilter,
    anchor: Option<&JournalRecord>,
) -> Result<Option<HistoryCursor>, AppError> {
    let Some(cursor) = encode_cursor(id, revision, filter)? else {
        return Ok(None);
    };
    if let Some(anchor) = anchor {
        Ok(Some(conversation_cursor(
            decode_cursor(cursor, filter)?,
            anchor.id.value(),
        )?))
    } else {
        Ok(Some(cursor))
    }
}
fn history_identity(id: journal::JournalId) -> HistoryId {
    let bytes = id.to_bytes();
    let mut scope = [0; 32];
    scope.copy_from_slice(&bytes[..32]);
    HistoryId {
        scope,
        value: id.value(),
    }
}
fn body_cursor(
    id: journal::JournalId,
    revision: u64,
    anchor: u64,
    part: u8,
) -> Result<HistoryCursor, AppError> {
    if !(1..=8).contains(&part) {
        return Err(AppError::Invalid);
    }
    let mut raw = [0; 48];
    raw[..32].copy_from_slice(&id.to_bytes()[..32]);
    raw[32..40].copy_from_slice(&revision.to_le_bytes());
    raw[40..48].copy_from_slice(&id.value().to_le_bytes());
    let mut bytes = conversation_cursor(journal::Cursor::from_bytes(&raw)?, anchor)?.as_bytes();
    bytes[48] = (part << 4) | 6;
    HistoryCursor::from_service(bytes).ok_or(AppError::Invalid)
}
fn text_chunk(mut text: &str, index: u8) -> Option<&str> {
    for at in 0..=index {
        let mut end = text.len().min(512);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if at == index {
            return Some(&text[..end]);
        }
        if end == text.len() {
            return None;
        }
        text = &text[end..];
    }
    None
}
fn text_chunk_count(mut text: &str) -> u8 {
    let mut count = 1;
    while text.len() > 512 {
        let mut end = 512;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text = &text[end..];
        count += 1;
    }
    count
}
fn same_conversation(a: &JournalRecord, b: &JournalRecord) -> bool {
    if a.id == b.id {
        return true;
    }
    if a.stable_sim == [0; 32] || a.stable_sim != b.stable_sim || a.number.is_empty() {
        return false;
    }
    let significant = |c: &u8| !b" ()-".contains(c);
    a.number
        .as_str()
        .bytes()
        .filter(significant)
        .eq(b.number.as_str().bytes().filter(significant))
}
impl<D: BlockDevice> Runtime<D> {
    fn local_record(&mut self, owner: AppId, kind: u8) -> Result<Record, AppError> {
        match self.read_owned(owner, 0) {
            Ok(bytes) => Record::decode(kind, &bytes),
            Err(AppError::NotFound) => Ok(Record::empty()),
            Err(e) => Err(e),
        }
    }
    /// Scan at most sixteen physical journal pages to return eight
    /// matching entries. A one-entry lookahead avoids advertising an empty
    /// next page. Continuations bind the original scope/revision and filter.
    fn communication_history(
        &mut self,
        filter: HistoryFilter,
        cursor: Option<HistoryCursor>,
    ) -> Result<HistoryPage, AppError> {
        if filter == HistoryFilter::Messages
            && cursor.is_none_or(|c| !matches!(c.as_bytes()[48] & 15, 4 | 6))
        {
            return self.communication_threads(cursor);
        }
        let mut anchor = None;
        let mut body_resume = None;
        let mut cursor = match cursor {
            Some(value) if matches!(value.as_bytes()[48] & 15, 4 | 6) => {
                if filter != HistoryFilter::Messages {
                    return Err(AppError::Invalid);
                }
                let bytes = value.as_bytes();
                let scope = self.communication_scope_id()?;
                if scope[..24] != bytes[..24] {
                    return Err(AppError::StaleInstance);
                }
                let id =
                    u64::from_le_bytes(bytes[40..48].try_into().map_err(|_| AppError::Invalid)?);
                let record = self.resolve_communication_record(id)?;
                if !matches_filter(&record, filter) {
                    return Err(AppError::NotFound);
                }
                anchor = Some(record);
                let mut raw = [0; 48];
                raw[..32].copy_from_slice(&scope);
                raw[32..].copy_from_slice(&bytes[24..40]);
                if bytes[48] & 15 == 6 {
                    let id = u64::from_le_bytes(
                        bytes[32..40].try_into().map_err(|_| AppError::Invalid)?,
                    );
                    raw[40..].copy_from_slice(
                        &id.checked_add(1).ok_or(AppError::Invalid)?.to_le_bytes(),
                    );
                    body_resume = Some((id, bytes[48] >> 4));
                }
                Some(journal::Cursor::from_bytes(&raw)?)
            }
            other => other
                .map(|value| decode_cursor(value, filter))
                .transpose()?,
        };
        let mut projection = HistoryPage::empty(filter);
        if let Some(record) = anchor.as_ref() {
            projection.conversation = Some(history_entry(record)?.id);
        }
        let mut count = 0;
        let mut resume = None;
        let mut revision = None;
        for _ in 0..16 {
            self.checkpoint()?;
            let page = self.read_communication_page(cursor)?;
            if revision.is_some_and(|revision| revision != page.revision) {
                return Err(AppError::StaleInstance);
            }
            revision = Some(page.revision);
            projection.revision = page.revision;
            for record in &page.records {
                if !matches_filter(record, filter)
                    || anchor
                        .as_ref()
                        .is_some_and(|a| !same_conversation(a, record))
                {
                    continue;
                }
                let assembled = if record.kind == journal::Kind::IncomingSms {
                    self.read_assembled_sms(record.id)?
                } else {
                    None
                };
                if let Some(message) = assembled.as_ref()
                    && message.latest != record.id
                {
                    continue;
                }
                if count == HISTORY_ENTRIES {
                    projection.next = resume;
                    self.checkpoint()?;
                    return Ok(projection);
                }
                let body = assembled.as_ref().map(|a| a.text.as_str());
                let total = body.map_or(1, text_chunk_count);
                let first = if let Some((id, part)) = body_resume.take() {
                    if id != record.id.value() || body.is_none() || part >= total {
                        return Err(AppError::StaleInstance);
                    }
                    part
                } else {
                    0
                };
                for part in first..total {
                    if count == HISTORY_ENTRIES {
                        let anchor = anchor.as_ref().ok_or(AppError::Invalid)?;
                        projection.next = Some(body_cursor(
                            record.id,
                            page.revision,
                            anchor.id.value(),
                            part,
                        )?);
                        self.checkpoint()?;
                        return Ok(projection);
                    }
                    let mut entry = history_entry(record)?;
                    if let Some(message) = assembled.as_ref() {
                        entry.id = history_identity(message.first);
                        entry.partial = false;
                        entry.text = paragraph(
                            text_chunk(message.text.as_str(), part).ok_or(AppError::Invalid)?,
                        )?;
                        if total > 1 {
                            entry.continuation =
                                Some(gen_app_contract::communication::Continuation { part, total });
                        }
                    }
                    projection.entries[count] = Some(entry);
                    count += 1;
                }
                if count == HISTORY_ENTRIES {
                    resume = history_cursor(record.id, page.revision, filter, anchor.as_ref())?;
                }
            }
            match page.next {
                Some(next) => {
                    cursor = Some(next);
                    projection.next = if let Some(anchor) = anchor.as_ref() {
                        Some(conversation_cursor(next, anchor.id.value())?)
                    } else {
                        let mut bytes = [0; 56];
                        bytes[..48].copy_from_slice(&next.to_bytes());
                        bytes[48] = filter.code() as u8;
                        HistoryCursor::from_service(bytes)
                    };
                }
                None => {
                    projection.next = None;
                    self.checkpoint()?;
                    return Ok(projection);
                }
            }
        }
        Ok(projection)
    }
    fn communication_detail(
        &mut self,
        filter: HistoryFilter,
        id: HistoryId,
    ) -> Result<HistoryPage, AppError> {
        let record = self.read_communication_record(journal_id(id)?)?;
        if !matches_filter(&record, filter) {
            return Err(AppError::NotFound);
        }
        let mut page = HistoryPage::empty(filter);
        page.detail = true;
        page.entries[0] = Some(history_entry(&record)?);
        self.checkpoint()?;
        Ok(page)
    }
    fn communication_threads(
        &mut self,
        cursor: Option<HistoryCursor>,
    ) -> Result<HistoryPage, AppError> {
        let before = if let Some(cursor) = cursor {
            let bytes = cursor.as_bytes();
            if bytes[48] != 5 {
                return Err(AppError::Invalid);
            }
            let scope = self.communication_scope_id()?;
            if bytes[..32] != scope {
                return Err(AppError::StaleInstance);
            }
            Some((
                u64::from_le_bytes(bytes[32..40].try_into().map_err(|_| AppError::Invalid)?),
                u64::from_le_bytes(bytes[40..48].try_into().map_err(|_| AppError::Invalid)?),
            ))
        } else {
            None
        };
        let (ids, revision, scope) = self.conversation_heads(before)?;
        let mut page = HistoryPage::empty(HistoryFilter::Messages);
        page.revision = revision;
        for (entry, id) in page
            .entries
            .iter_mut()
            .zip(ids[..HISTORY_ENTRIES].iter().flatten())
        {
            let record = self.resolve_communication_record(*id)?;
            if !matches_filter(&record, HistoryFilter::Messages) {
                return Err(AppError::StaleInstance);
            }
            *entry = Some(history_entry(&record)?);
        }
        if ids[HISTORY_ENTRIES].is_some() {
            let mut bytes = [0; 56];
            bytes[..32].copy_from_slice(&scope);
            bytes[32..40].copy_from_slice(&revision.to_le_bytes());
            bytes[40..48].copy_from_slice(
                &ids[HISTORY_ENTRIES - 1]
                    .ok_or(AppError::Invalid)?
                    .to_le_bytes(),
            );
            bytes[48] = 5;
            page.next = HistoryCursor::from_service(bytes);
        }
        self.checkpoint()?;
        Ok(page)
    }
    fn communication_conversation(&mut self, id: HistoryId) -> Result<HistoryPage, AppError> {
        let anchor = self.read_communication_record(journal_id(id)?)?;
        if !matches_filter(&anchor, HistoryFilter::Messages) {
            return Err(AppError::NotFound);
        }
        let first = self.read_communication_page(None)?;
        let mut raw = [0; 48];
        raw[..32].copy_from_slice(&id.scope);
        raw[32..40].copy_from_slice(&first.revision.to_le_bytes());
        // The current authenticated index, not a presentation-supplied count.
        let before = first
            .records
            .first()
            .map_or(1, |r| r.id.value().saturating_add(1));
        raw[40..48].copy_from_slice(&before.to_le_bytes());
        let cursor = conversation_cursor(journal::Cursor::from_bytes(&raw)?, id.value)?;
        self.communication_history(HistoryFilter::Messages, Some(cursor))
    }
    fn communication_notification(
        &mut self,
        target: gen_app_contract::notifications::Target,
    ) -> Result<HistoryPage, AppError> {
        use gen_app_contract::notifications::Target;
        let (subscription, id, filter) = match target {
            Target::Conversation {
                subscription,
                conversation,
            } => (subscription, conversation, HistoryFilter::Messages),
            Target::CallHistory {
                subscription,
                entry,
            } => (subscription, entry, HistoryFilter::Calls(CallFilter::All)),
            _ => return Err(AppError::Invalid),
        };
        let record = self.resolve_communication_record(id)?;
        if record.subscription != subscription || !matches_filter(&record, filter) {
            return Err(AppError::NotFound);
        }
        let identity = history_entry(&record)?.id;
        if filter == HistoryFilter::Messages
            && !matches!(
                record.kind,
                journal::Kind::IncomingMms | journal::Kind::OutgoingMms
            )
        {
            self.communication_conversation(identity)
        } else {
            self.communication_detail(filter, identity)
        }
    }
    /// Called only by the trusted service actor for an unlocked foreground hub.
    /// No syscall exports this operation to an application or external provider.
    pub fn communication(
        &mut self,
        manager: &ApplicationManager,
        command: Command,
    ) -> Result<Projection, AppError> {
        if matches!(command, Command::CancelPending { .. }) {
            self.cancel_communication_pending();
            return Ok(Projection::EMPTY);
        }
        self.key()?;
        self.checkpoint()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let resource = match command {
            Command::History { filter, .. } | Command::OpenHistory { filter, .. } => {
                Some(history_resource(filter))
            }
            Command::OpenConversation { .. }
            | Command::ReadMmsPart { .. }
            | Command::CloseMmsPart { .. }
            | Command::RetrieveMms { .. } => Some(Resource::MessagesRead),
            Command::OpenNotification(target) => match target {
                gen_app_contract::notifications::Target::Conversation { .. } => {
                    Some(Resource::MessagesRead)
                }
                gen_app_contract::notifications::Target::CallHistory { .. } => {
                    Some(Resource::CallHistory)
                }
                _ => return Err(AppError::Invalid),
            },
            _ => None,
        };
        if resource.is_some_and(|resource| manager.policy().killed(resource)) {
            return Err(AppError::Denied);
        }
        let mut out = Projection::EMPTY;
        match command {
            Command::ReadMmsPart {
                id,
                revision,
                part,
                offset,
            } => {
                out.history = Some(self.communication_detail(HistoryFilter::Messages, id)?);
                out.mms =
                    Some(self.communication_mms(manager, id, Some((revision, part, offset)))?);
            }
            Command::CloseMmsPart { id } => {
                out.history = Some(self.communication_detail(HistoryFilter::Messages, id)?);
                out.mms = Some(self.communication_mms(manager, id, None)?);
            }
            // Network retrieval belongs to Connections after actual profile
            // admission; it cannot be performed by this local-read handler.
            Command::RetrieveMms { .. } => return Err(AppError::Unsupported),
            Command::OpenNotification(target) => {
                out.history = Some(self.communication_notification(target)?)
            }
            Command::OpenConversation { anchor } => {
                out.history = Some(self.communication_conversation(anchor)?)
            }
            Command::History { filter, cursor } => {
                out.history = Some(self.communication_history(filter, cursor)?)
            }
            Command::OpenHistory { filter, id } => {
                out.history = Some(self.communication_detail(filter, id)?)
            }
            _ => {}
        }
        if out.mms.is_none()
            && let Some(id) = out.history.as_ref().filter(|p| p.detail).and_then(|p| {
                p.entries
                    .iter()
                    .flatten()
                    .find(|e| matches!(e.kind, HistoryKind::IncomingMms | HistoryKind::OutgoingMms))
                    .map(|e| e.id)
            })
        {
            out.mms = Some(self.communication_mms(manager, id, None)?);
        }
        if !manager.policy().killed(Resource::Contacts) {
            let mut record = self.local_record(AppId::Contacts, 4)?;
            if let Command::Favorite { id, favorite } = command {
                if !self.feature(gen_system::account::Feature::SaveContact) {
                    return Err(AppError::AccountRequired);
                }
                let i = record
                    .ids
                    .iter()
                    .position(|v| *v == id && id != 0)
                    .ok_or(AppError::NotFound)?;
                if favorite {
                    record.favorites |= 1 << i;
                } else {
                    record.favorites &= !(1 << i);
                }
                let mut bytes = Zeroizing::new([0; BYTES]);
                let n = record.encode(4, &mut bytes)?;
                self.checkpoint()?;
                self.write_owned(AppId::Contacts, 0, &bytes[..n])?;
            }
            if let Command::PrepareContact { id, target } = command {
                out.prepared = Some(PreparedContact::from_record(&record, id, target)?);
            }
            out.contacts_from(&record);
        } else if matches!(
            command,
            Command::Favorite { .. } | Command::PrepareContact { .. }
        ) {
            return Err(AppError::Denied);
        } else {
            out.contacts_error = Some(AppError::Denied);
        }
        if !manager.policy().killed(Resource::MessagesRead) {
            let messages = self.local_record(AppId::Messages, 5)?;
            out.recipient = messages.draft[0];
            out.draft = messages.draft[1];
        }
        if !manager.policy().killed(Resource::CallHistory) {
            let calls = self.local_record(AppId::Phone, 3)?;
            out.dial = calls.draft[1];
        }
        self.checkpoint()?;
        out.available = true;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logical_message_chunks_preserve_every_utf8_boundary() {
        for text in [
            "a".repeat(4096),
            "界".repeat(1365),
            "é".repeat(2048),
            "abc\n".repeat(1024),
        ] {
            let total = text_chunk_count(&text);
            assert!((1..=9).contains(&total));
            let mut restored = alloc::string::String::new();
            for part in 0..total {
                let chunk = text_chunk(&text, part).unwrap();
                assert!(chunk.len() <= 512);
                restored.push_str(chunk);
            }
            assert_eq!(restored, text);
            assert!(text_chunk(&text, total).is_none());
        }
    }
}
