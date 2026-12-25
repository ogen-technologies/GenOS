//! Trusted publication gateway. Views receive metadata and guarded values,
//! never the broker itself. Time comes from the same monitor as permissions.
use super::Shell;
use gen_desktop::data::{DataError, Field, MAX_TTL, TEXT_BYTES, Text, Value};
use gen_policy::App;

impl Shell {
    pub fn publication_revision(&self) -> u64 {
        self.publications
            .revision()
            .saturating_add(self.native_publications.revision())
    }
    pub fn widget_shared(&self, field: Field) -> bool {
        if let Field::Application(id, index, _) = field {
            return index < 8
                && self
                    .applications
                    .get(id)
                    .is_some_and(|r| r.field_grants & (1 << index) != 0);
        }
        self.publications.shared(field)
    }
    pub fn publish_execution(&mut self, caller: App, code: Option<i64>, now: u64) {
        if self
            .applications
            .trusted_policy_mut()
            .observe_time(now)
            .is_err()
            || self.applications.policy().locked()
        {
            return;
        }
        let field = match caller {
            App::Atlas => Field::AtlasStatus,
            App::Capture => Field::CaptureStatus,
            App::Notes => return,
            _ => return,
        };
        let message = match code {
            Some(-13) => "Accès refusé",
            Some(-19) => "Pilote indisponible",
            Some(n) if n >= 0 => "Démonstration exécutée",
            None => "Exécution interrompue",
            _ => "Erreur de service",
        };
        if let Ok(text) = Text::new(message) {
            let _ = self
                .publications
                .publish(caller, field, Value::Text(text), now, MAX_TTL);
        }
    }
    /// Administrative consent, independent for each field. Revocation remains
    /// possible even after a clock fault; enabling cannot revive a closed monitor.
    pub fn widget_share(&mut self, field: Field, enabled: bool, now: u64) -> Result<(), DataError> {
        if matches!(field, Field::Application(..)) {
            return Err(DataError::NotShared);
        }
        if !enabled {
            self.publications.grant(field, false);
            return Ok(());
        }
        self.applications
            .trusted_policy_mut()
            .observe_time(now)
            .map_err(|_| DataError::ClockRollback)?;
        self.publications.grant(field, true);
        if field.owner() == Some(App::Notes) && !self.applications.policy().locked() {
            self.publish_note_field(field, now);
        }
        Ok(())
    }
    fn publish_note_field(&mut self, field: Field, now: u64) {
        let note = &self.notes[App::Notes.index()];
        let value = match field {
            Field::NotePreview => {
                // Note storage accepts printable ASCII, so truncation is a UTF-8 boundary.
                let text =
                    core::str::from_utf8(&note.bytes[..note.len.min(TEXT_BYTES)]).unwrap_or("");
                let Ok(text) = Text::new(text) else { return };
                Value::Text(text)
            }
            Field::NoteCount => Value::Number(i64::from(note.len > 0)),
            _ => return,
        };
        let _ = self
            .publications
            .publish(App::Notes, field, value, now, MAX_TTL);
    }
    pub(super) fn publish_notes(&mut self, caller: App, now: u64) {
        // Called only after the note-write permission and time have been checked.
        if caller == App::Notes {
            self.publish_note_field(Field::NotePreview, now);
            self.publish_note_field(Field::NoteCount, now);
        }
    }
    pub fn publish_widget(&mut self, caller: App, bytes: &[u8], now: u64) -> Result<(), DataError> {
        self.applications
            .trusted_policy_mut()
            .observe_time(now)
            .map_err(|_| DataError::ClockRollback)?;
        if self.applications.policy().locked() {
            return Err(DataError::Locked);
        }
        self.publications.publish_wire(caller, bytes, now)
    }
    pub fn widget_value(&self, field: Field, now: u64) -> Result<Value, DataError> {
        if !self.applications.policy().time_valid(now) {
            return Err(DataError::ClockRollback);
        }
        if let Field::Application(id, index, kind) = field {
            return self.native_value(id, index, kind, now);
        }
        if !self.publications.shared(field) {
            return Err(DataError::NotShared);
        }
        match field {
            Field::Uptime => Ok(Value::Number(now.min(i64::MAX as u64) as i64)),
            Field::Decisions => Ok(Value::Number(
                self.applications.policy().audit().len() as i64
            )),
            Field::Accesses => Ok(Value::Number(
                App::ALL
                    .iter()
                    .map(|app| {
                        gen_policy::Resource::ALL
                            .iter()
                            .filter(|r| {
                                self.applications
                                    .policy()
                                    .blocked_reason(*app, **r, now)
                                    .is_none()
                            })
                            .count() as i64
                    })
                    .sum(),
            )),
            _ => self
                .publications
                .read(field, now, self.applications.policy().locked()),
        }
    }
}
