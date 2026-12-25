//! Purpose-specific trusted supervisor entry point. Neither the SDK nor a
//! model can obtain a mutable Policy or turn this decision into a reusable rule.
use super::*;

impl Policy {
    /// Runtime's reserved builtin Assistant only, after consuming an exact
    /// reviewed orchestration Permit. Runtime must validate the AppId and live
    /// instance; Policy validates the registered subjects and declarations.
    ///
    /// Unlike ordinary app sharing, this explicit single-action user consent
    /// does not require a standing DataShare grant for the nonvisual Assistant.
    /// It never changes rules, foreground, leases or the recipient's rights.
    /// Returning a value from the recipient still uses ordinary authorization.
    pub fn authorize_reviewed_assistant_transfer(
        &mut self,
        sender: App,
        recipient: App,
        now: u64,
    ) -> Result<(), Reason> {
        let result = (|| {
            self.observe_time(now)?;
            if sender == recipient || !self.is_registered(sender) || !self.is_registered(recipient)
            {
                return Err(Reason::WrongSubject);
            }
            if !self.declared(sender).contains(Resource::DataShare)
                || !self.declared(recipient).contains(Resource::DataShare)
            {
                return Err(Reason::NoGrant);
            }
            if self.locked {
                return Err(Reason::Locked);
            }
            if self.killed(Resource::DataShare) {
                return Err(Reason::KillSwitch);
            }
            self.note_system_read(Resource::DataShare)
        })();
        self.share_event(
            now,
            sender,
            recipient,
            DataClass::ActionPayload,
            match result {
                Ok(()) => EventKind::ShareAllowed,
                Err(reason) => EventKind::ShareDenied(reason),
            },
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_transfer_is_purpose_only_and_preserves_rules_and_foreground() {
        let mut policy = Policy::new();
        let sender = policy
            .register(Permissions::NONE.with(Resource::DataShare), 0)
            .unwrap();
        let recipient = policy
            .register(Permissions::NONE.with(Resource::DataShare), 0)
            .unwrap();
        policy.set_locked(false, 0).unwrap();
        policy.set_foreground(Some(App::Notes), 0).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, recipient, 0),
            Ok(())
        );
        assert_eq!(policy.rule(sender, Resource::DataShare), Rule::DENY);
        assert_eq!(policy.rule(recipient, Resource::DataShare), Rule::DENY);
        assert_eq!(policy.foreground(), Some(App::Notes));
        assert!(policy.resource_was_issued(Resource::DataShare));
        let audit = policy.audit().newest(0).unwrap();
        assert_eq!(audit.kind, EventKind::ShareAllowed);
        assert_eq!(audit.data_class, Some(DataClass::ActionPayload));
        assert_eq!(audit.recipient, Some(recipient));
        assert!(
            policy
                .authorize_action_transfer(sender, recipient, 0)
                .is_err()
        );
    }
    #[test]
    fn declaration_lock_kill_clock_and_stale_subjects_fail_closed() {
        let mut policy = Policy::new();
        let sender = policy
            .register(Permissions::NONE.with(Resource::DataShare), 0)
            .unwrap();
        let recipient = policy.register(Permissions::NONE, 0).unwrap();
        policy.set_locked(false, 0).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, recipient, 0),
            Err(Reason::NoGrant)
        );
        policy
            .update_declarations(recipient, Permissions::NONE.with(Resource::DataShare), 0)
            .unwrap();
        policy.set_locked(true, 0).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, recipient, 0),
            Err(Reason::Locked)
        );
        policy.set_locked(false, 0).unwrap();
        policy.set_kill(Resource::DataShare, true, 0).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, recipient, 0),
            Err(Reason::KillSwitch)
        );
        policy.set_kill(Resource::DataShare, false, 0).unwrap();
        policy.unregister(recipient, 0).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, recipient, 0),
            Err(Reason::WrongSubject)
        );
        policy.observe_time(2).unwrap();
        assert_eq!(
            policy.authorize_reviewed_assistant_transfer(sender, App::Notes, 1),
            Err(Reason::ClockRollback)
        );
    }
}
