//! Bounded encrypted local mutation receipts. Prepared is an uncertain outcome
//! after interruption, never an invitation to automatically replay an operation.
use super::*;
use gen_assistant::tools::ToolKind;
use gen_storage::ObjectId;
const CAPACITY: usize = 32;
const SLOT: u32 = 0x4153_0001;
const MAGIC: &[u8; 8] = b"OGAJ\0\x01\0\0";
const ROW: usize = 50;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MutationOutcome {
    Prepared,
    Committed,
    Denied,
    Failed,
    Indeterminate,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mutation {
    pub id: u64,
    pub epoch: u64,
    pub session: u64,
    pub run: u64,
    pub step: u64,
    pub time: u64,
    pub tool: ToolKind,
    pub outcome: MutationOutcome,
}
pub struct MutationTicket {
    id: u64,
    root: ObjectId,
    binding: Binding,
}
impl MutationTicket {
    pub fn id(&self) -> u64 {
        self.id
    }
}
fn kind(value: ToolKind) -> u8 {
    match value {
        ToolKind::OsControl => 1,
        ToolKind::OsAction => 2,
        ToolKind::StudioPatch => 3,
        ToolKind::StudioAuthoring => 4,
        _ => 0,
    }
}
fn outcome(value: MutationOutcome) -> u8 {
    match value {
        MutationOutcome::Prepared => 0,
        MutationOutcome::Committed => 1,
        MutationOutcome::Denied => 2,
        MutationOutcome::Failed => 3,
        MutationOutcome::Indeterminate => 4,
    }
}
fn encode(entries: &[Mutation]) -> Zeroizing<Vec<u8>> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(9 + entries.len() * ROW));
    bytes.extend_from_slice(MAGIC);
    bytes.push(entries.len() as u8);
    for entry in entries {
        for value in [
            entry.id,
            entry.epoch,
            entry.session,
            entry.run,
            entry.step,
            entry.time,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(kind(entry.tool));
        bytes.push(outcome(entry.outcome));
    }
    bytes
}
fn decode(bytes: &[u8]) -> Result<Vec<Mutation>, AppError> {
    if bytes.len() < 9
        || &bytes[..8] != MAGIC
        || usize::from(bytes[8]) > CAPACITY
        || bytes.len() != 9 + usize::from(bytes[8]) * ROW
    {
        return Err(AppError::Authentication);
    }
    let mut entries = Vec::with_capacity(usize::from(bytes[8]));
    for bytes in bytes[9..].chunks_exact(ROW) {
        let number = |i| -> Result<u64, AppError> {
            Ok(u64::from_le_bytes(
                bytes[i..i + 8]
                    .try_into()
                    .map_err(|_| AppError::Authentication)?,
            ))
        };
        let entry = Mutation {
            id: number(0)?,
            epoch: number(8)?,
            session: number(16)?,
            run: number(24)?,
            step: number(32)?,
            time: number(40)?,
            tool: match bytes[48] {
                1 => ToolKind::OsControl,
                2 => ToolKind::OsAction,
                3 => ToolKind::StudioPatch,
                4 => ToolKind::StudioAuthoring,
                _ => return Err(AppError::Authentication),
            },
            outcome: match bytes[49] {
                0 => MutationOutcome::Prepared,
                1 => MutationOutcome::Committed,
                2 => MutationOutcome::Denied,
                3 => MutationOutcome::Failed,
                4 => MutationOutcome::Indeterminate,
                _ => return Err(AppError::Authentication),
            },
        };
        if [entry.id, entry.epoch, entry.session, entry.run, entry.step].contains(&0)
            || entries
                .iter()
                .any(|previous: &Mutation| previous.id == entry.id)
        {
            return Err(AppError::Authentication);
        }
        entries.push(entry);
    }
    Ok(entries)
}
impl<D: BlockDevice> Runtime<D> {
    fn assistant_journal_scope(&mut self) -> Result<([u8; 32], ObjectId), AppError> {
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        self.private_scope(AppId::Assistant, SLOT)
    }
    /// Private metadata only. No prompts, values, credentials, patches or model
    /// output are retained in the receipt journal.
    pub fn assistant_mutations(&mut self) -> Result<Vec<Mutation>, AppError> {
        let result = (|| {
            let (scope, root) = self.assistant_journal_scope()?;
            if !self.store.contains(root) {
                return Ok(Vec::new());
            }
            let record = self.store.read(root).map_err(storage)?;
            let clear = self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .decrypt_scoped(&scope, &root.0, record.revision, &record.bytes)?;
            self.checkpoint()?;
            decode(&clear)
        })();
        if matches!(result, Err(AppError::Storage | AppError::Authentication)) {
            self.invalidate_private_state();
        }
        result
    }
    fn save_assistant_mutations(
        &mut self,
        entries: &mut [Mutation],
        assign: bool,
    ) -> Result<u64, AppError> {
        let (scope, root) = self.assistant_journal_scope()?;
        self.checkpoint()?;
        let mut tx = self
            .store
            .begin(gen_crypto::MAX_RECORD + 2048)
            .map_err(storage)?;
        let revision = tx.revision();
        if assign {
            entries.last_mut().ok_or(AppError::Invalid)?.id = revision;
        }
        let clear = encode(entries);
        let encrypted = Zeroizing::new(
            self.vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .encrypt_scoped(&scope, &root.0, revision, &clear)?,
        );
        if self.operation_probe.is_some_and(|probe| !probe()) {
            return Err(AppError::StaleInstance);
        }
        tx.put(root, &encrypted).map_err(storage)?;
        tx.commit().map_err(storage)?;
        self.checkpoint()?;
        Ok(revision)
    }
    /// Durable intent precedes the actual side effect. A full journal with only
    /// unresolved operations refuses more mutations instead of losing evidence.
    pub fn begin_assistant_mutation(
        &mut self,
        m: &ApplicationManager,
        authority: &mut ToolAuthority,
        epoch: u64,
        now: u64,
    ) -> Result<MutationTicket, AppError> {
        self.clock(now)?;
        self.validate_assistant_tool(m, authority, epoch, now)?;
        if authority.journal_attempted {
            return Err(AppError::StaleInstance);
        }
        if !authority.call().tool.kind().mutation() {
            return Err(AppError::Invalid);
        }
        // A storage error may mean the intent reached durable media. The same
        // authority cannot retry even when no ticket could be returned.
        authority.journal_attempted = true;
        let mut entries = self.assistant_mutations()?;
        if entries.len() == CAPACITY {
            let i = entries
                .iter()
                .position(|entry| {
                    !matches!(
                        entry.outcome,
                        MutationOutcome::Prepared | MutationOutcome::Indeterminate
                    )
                })
                .ok_or(AppError::Capacity)?;
            entries.remove(i);
        }
        let (_, root) = self.assistant_journal_scope()?;
        entries.push(Mutation {
            id: 0,
            epoch,
            session: authority.stamp().scope().session,
            run: authority.stamp().run().get(),
            step: authority.stamp().step().get(),
            time: now,
            tool: authority.call().tool.kind(),
            outcome: MutationOutcome::Prepared,
        });
        let id = self.save_assistant_mutations(&mut entries, true)?;
        authority.journaled = true;
        Ok(MutationTicket {
            id,
            root,
            binding: authority.binding.clone(),
        })
    }
    /// Receipt bookkeeping grants no new work. Project/policy revisions may
    /// legitimately have changed in the committed mutation; vault/account and
    /// exact durable ticket still have to match. Lost keys leave Prepared.
    pub fn finish_assistant_mutation(
        &mut self,
        ticket: MutationTicket,
        outcome: MutationOutcome,
    ) -> Result<(), AppError> {
        if outcome == MutationOutcome::Prepared {
            return Err(AppError::Invalid);
        }
        self.key()?;
        if self.execution_session != ticket.binding.stamp.scope().session
            || self.data_scope() != Some(ticket.binding.scope)
        {
            return Err(AppError::StaleInstance);
        }
        let (_, root) = self.assistant_journal_scope()?;
        if root != ticket.root {
            return Err(AppError::StaleInstance);
        }
        let mut entries = self.assistant_mutations()?;
        let entry = entries
            .iter_mut()
            .find(|entry| entry.id == ticket.id && entry.outcome == MutationOutcome::Prepared)
            .ok_or(AppError::StaleInstance)?;
        entry.outcome = outcome;
        self.save_assistant_mutations(&mut entries, false)?;
        Ok(())
    }
}
