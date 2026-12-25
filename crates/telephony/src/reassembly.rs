//! Bounded, volatile SMS concatenation before encrypted durable ingestion.
//! Callers acknowledge reception only after committing the returned message.
use crate::{
    Error, SubscriptionId, Text,
    sms::{Alphabet, Concatenation, DeliveredSms, MAX_PARTS, Timestamp},
};

pub const MAX_ASSEMBLIES: usize = 4;
pub const MAX_ASSEMBLED_TEXT: usize = 4096;
struct Assembly {
    scope: zeroize::Zeroizing<[u8; 32]>,
    subscription: SubscriptionId,
    origin: Text<32>,
    reference: u16,
    wide: bool,
    total: u8,
    alphabet: Alphabet,
    class: Option<u8>,
    deadline: u64,
    first_timestamp: Option<Timestamp>,
    parts: [Option<Text<512>>; MAX_PARTS],
}
#[derive(Debug, Eq, PartialEq)]
pub struct AssembledSms {
    pub subscription: SubscriptionId,
    pub origin: Text<32>,
    pub timestamp: Timestamp,
    pub text: Text<MAX_ASSEMBLED_TEXT>,
    pub parts: u8,
    pub class: Option<u8>,
}
#[derive(Debug, Eq, PartialEq)]
// Owned bounded message; processing is off the render path and does not allocate.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Pending,
    Duplicate,
    Complete(AssembledSms),
}
pub struct Reassembler {
    slots: [Option<Assembly>; MAX_ASSEMBLIES],
    ttl: u64,
    last_now: u64,
}
impl Reassembler {
    pub fn new(ttl: u64) -> Result<Self, Error> {
        if ttl == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            slots: core::array::from_fn(|_| None),
            ttl,
            last_now: 0,
        })
    }
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
    }
    pub fn remove_subscription(&mut self, id: SubscriptionId) {
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|s| s.subscription == id) {
                *slot = None;
            }
        }
    }
    pub fn pending(&self) -> usize {
        self.slots.iter().flatten().count()
    }
    pub fn next_deadline(&self) -> Option<u64> {
        self.slots.iter().flatten().map(|s| s.deadline).min()
    }
    pub fn expire(&mut self, now: u64) -> Result<usize, Error> {
        if now < self.last_now {
            self.clear();
            return Err(Error::Invalid);
        }
        self.last_now = now;
        let mut count = 0;
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|s| now >= s.deadline) {
                *slot = None;
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn ingest(
        &mut self,
        subscription: SubscriptionId,
        message: DeliveredSms,
        now: u64,
    ) -> Result<Outcome, Error> {
        self.ingest_scoped([0; 32], subscription, message, now)
    }
    /// Durable ingestion supplies the stable SIM scope. A locally reused slot
    /// or subscription ID cannot merge fragments belonging to another card.
    pub fn ingest_scoped(
        &mut self,
        scope: [u8; 32],
        subscription: SubscriptionId,
        message: DeliveredSms,
        now: u64,
    ) -> Result<Outcome, Error> {
        self.expire(now)?;
        let Some(concat) = message.concatenation else {
            return Ok(Outcome::Complete(AssembledSms {
                subscription,
                origin: message.origin,
                timestamp: message.timestamp,
                text: Text::new(message.text.as_str())?,
                parts: 1,
                class: message.class,
            }));
        };
        validate(concat)?;
        let existing = self.slots.iter().position(|slot| {
            slot.as_ref().is_some_and(|s| {
                *s.scope == scope
                    && s.subscription == subscription
                    && s.origin == message.origin
                    && s.reference == concat.reference
                    && s.wide == concat.wide
            })
        });
        let slot = if let Some(index) = existing {
            let old = self.slots[index].as_ref().expect("assembly");
            if old.total != concat.total
                || old.alphabet != message.alphabet
                || old.class != message.class
            {
                return Err(Error::Invalid);
            }
            index
        } else {
            let index = self
                .slots
                .iter()
                .position(Option::is_none)
                .ok_or(Error::Busy)?;
            let deadline = now.checked_add(self.ttl).ok_or(Error::Bounds)?;
            self.slots[index] = Some(Assembly {
                scope: zeroize::Zeroizing::new(scope),
                subscription,
                origin: message.origin.clone(),
                reference: concat.reference,
                wide: concat.wide,
                total: concat.total,
                alphabet: message.alphabet,
                class: message.class,
                deadline,
                first_timestamp: None,
                parts: core::array::from_fn(|_| None),
            });
            index
        };
        let a = self.slots[slot].as_mut().expect("assembly");
        let part = concat.part as usize - 1;
        if let Some(old) = a.parts[part].as_ref() {
            return if *old == message.text {
                Ok(Outcome::Duplicate)
            } else {
                Err(Error::Invalid)
            };
        }
        if part == 0 {
            a.first_timestamp = Some(message.timestamp);
        }
        a.parts[part] = Some(message.text);
        if a.parts[..a.total as usize].iter().any(Option::is_none) {
            return Ok(Outcome::Pending);
        }
        let mut text = Text::empty();
        for part in a.parts[..a.total as usize].iter().flatten() {
            for c in part.as_str().chars() {
                text.push(c)?;
            }
        }
        let a = self.slots[slot].take().expect("complete assembly");
        Ok(Outcome::Complete(AssembledSms {
            subscription,
            origin: a.origin,
            timestamp: a.first_timestamp.expect("part one"),
            text,
            parts: a.total,
            class: a.class,
        }))
    }
}
fn validate(c: Concatenation) -> Result<(), Error> {
    if c.total < 2
        || c.total as usize > MAX_PARTS
        || c.part == 0
        || c.part > c.total
        || (!c.wide && c.reference > 255)
    {
        Err(Error::Bounds)
    } else {
        Ok(())
    }
}
impl Drop for Reassembler {
    fn drop(&mut self) {
        self.clear();
    }
}
