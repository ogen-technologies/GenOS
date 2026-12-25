//! Instruments for the trusted orchestration boundary, never an inference provider.
use super::*;
use gen_assistant::{self as a, ports::*, tools::*, *};
use gen_system::assistant::{
    Budget, Consent, Environment, Execution as Cpu, Isolation, Requirements, WorkLease,
    intent::{Source as ContextSource, SourceContextScoped},
};
struct ModelPort {
    outputs: std::collections::VecDeque<String>,
    active: Option<Stamp>,
    cpu: u64,
}
impl Inference for ModelPort {
    fn loaded_model(&self) -> Option<Model> {
        Some(Model::Qwen35SmallQ4Km)
    }
    fn requirements(&self) -> Requirements {
        Requirements {
            memory_bytes: 600_000_000,
            cpu_millis_per_second: 100,
            execution: Cpu::Cpu,
            voice: false,
            max_step_us: 1000,
        }
    }
    fn isolation(&self) -> Isolation {
        Isolation::UserTask
    }
    fn cpu_time_us(&self) -> u64 {
        self.cpu
    }
    fn submit(&mut self, g: &Generation<'_>, _: WorkLease) -> a::Result<InferenceId> {
        self.cpu += 1;
        self.active = Some(g.stamp);
        Ok(InferenceId(1))
    }
    fn poll(&mut self, _: InferenceId, _: WorkLease, out: &mut [u8]) -> a::Result<InferencePoll> {
        self.cpu += 1;
        let text = self.outputs.pop_front().ok_or(a::Error::Backend)?;
        out[..text.len()].copy_from_slice(text.as_bytes());
        Ok(InferencePoll::Complete {
            stamp: self.active.unwrap(),
            bytes: text.len(),
        })
    }
    fn cancel(&mut self, _: InferenceId) -> a::Result<Cancellation> {
        self.active = None;
        Ok(Cancellation::Complete)
    }
    fn poll_cancel(&mut self, _: InferenceId) -> a::Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
    fn suspend(&mut self, _: InferenceId) -> a::Result<()> {
        Ok(())
    }
}
#[derive(Default)]
struct Capture(Option<(Call, Permit)>);
impl ToolBroker for Capture {
    fn submit(&mut self, r: ToolRequest<'_>, p: Permit) -> a::Result<ToolId> {
        assert!(p.permits(&r));
        self.0 = Some((r.call.clone(), p));
        Ok(ToolId(1))
    }
    fn poll(&mut self, _: ToolId) -> a::Result<ToolPoll> {
        Ok(ToolPoll::Pending)
    }
    fn cancel(&mut self, _: ToolId) -> a::Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
    fn poll_cancel(&mut self, _: ToolId) -> a::Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
}
fn selected(r: &Runtime<Disk>) -> (Scope, SourceContextScoped) {
    let scope = Scope {
        epoch: 7,
        session: r.assistant_session_generation().unwrap(),
        context_revision: 1,
        project: None,
    };
    (
        scope,
        SourceContextScoped {
            source: ContextSource::Home,
            epoch: 7,
            session: scope.session,
            context_revision: 1,
        },
    )
}
fn reviewed(scope: Scope, tool: &str, args: &str) -> (Call, Permit) {
    let mut model=ModelPort{outputs:std::collections::VecDeque::from([
        r#"{"schema":1,"kind":"delegate","tasks":[{"id":1,"role":"os","goal":"Selected action","after":[]}]}"#.into(),
        format!(r#"{{"schema":1,"kind":"tools","calls":[{{"tool":"{tool}","intention":"Selected action","args":{args}}}]}}"#),
    ]),active:None,cpu:0};
    let mut broker = Capture::default();
    let mut actor = Orchestrator::new(Model::Qwen35SmallQ4Km);
    actor
        .begin(
            a::context::Context::new(scope).unwrap(),
            Domain::Os,
            "Selected action",
            0,
        )
        .unwrap();
    for now_ms in 0..100 {
        let env = Environment {
            budget: Budget {
                memory_bytes: 700_000_000,
                cpu_millis_per_second: 100,
                accelerator: false,
                microphone: false,
                isolation: Isolation::UserTask,
                max_step_us: 1000,
            },
            consent: Consent {
                enabled: true,
                microphone: false,
            },
            unlocked: true,
            security_epoch: scope.epoch,
            now_ms,
        };
        while actor.take_event().is_some() {}
        actor.advance(&mut model, &mut broker, scope, env).unwrap();
        if let Some((id, _)) = actor.pending_review() {
            actor.confirm(id, scope, true).unwrap();
        }
        if let Some(value) = broker.0.take() {
            return value;
        }
    }
    panic!("typed review did not reach broker")
}
fn enable(r: &mut Runtime<Disk>, m: &mut ApplicationManager) -> AppInstanceId {
    r.save_assistant_preferences(gen_system::assistant::Preferences {
        enabled: true,
        voice: false,
    })
    .unwrap();
    m.admit_assistant(0).unwrap();
    m.prepare_action(AppId::Assistant).unwrap()
}
fn action_json(id: AppId) -> String {
    let target = id.0.iter().map(|v| format!("{v:02x}")).collect::<String>();
    format!(r#"{{"application":"{target}","action":1,"arguments":[7]}}"#)
}
#[test]
fn reviewed_background_action_uses_existing_target_broker_without_foreground_or_standing_grant() {
    let (mut r, mut m, target) = fixture();
    let caller = enable(&mut r, &mut m);
    let focus = m.launch(AppId::Notes, 0).unwrap();
    assert!(
        r.propose_assistant_action(&m, caller, request(target, 1), 0)
            .is_err()
    );
    let (scope, source) = selected(&r);
    let (call, permit) = reviewed(scope, "os.action", &action_json(target));
    let mut authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    let ticket = r
        .begin_assistant_mutation(&m, &mut authority, 7, 0)
        .unwrap();
    assert!(matches!(
        r.begin_assistant_mutation(&m, &mut authority, 7, 0),
        Err(AppError::StaleInstance)
    ));
    let execution = r
        .execute_reviewed_assistant_action(&mut m, authority, 7, 0)
        .unwrap();
    assert_eq!(m.policy().foreground(), Some(focus.subject));
    assert_eq!(
        m.policy().rule(caller.subject, Resource::DataShare),
        Rule::DENY
    );
    assert!(r.validate_action_execution(&m, &execution, 0).is_ok());
    assert_eq!(
        r.finish_action_execution(&mut m, execution, Ok(None), 0)
            .result,
        Ok(None)
    );
    r.finish_assistant_mutation(ticket, gen_runtime::assistant::MutationOutcome::Committed)
        .unwrap();
    let records = r.assistant_mutations().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].outcome,
        gen_runtime::assistant::MutationOutcome::Committed
    );
}
#[test]
fn unrelated_principal_changed_consent_epoch_lock_and_global_kill_revoke_the_scoped_tool() {
    let (mut r, mut m, _) = fixture();
    let caller = enable(&mut r, &mut m);
    let (scope, source) = selected(&r);
    let other = m.launch(AppId::Notes, 0).unwrap();
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    assert!(matches!(
        r.authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: other,
                source,
                epoch: 7,
                now_seconds: 0
            }
        ),
        Err(AppError::Denied)
    ));
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    let authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    assert!(r.validate_assistant_tool(&m, &authority, 8, 0).is_err());
    r.save_assistant_preferences(gen_system::assistant::Preferences::default())
        .unwrap();
    assert!(r.validate_assistant_tool(&m, &authority, 7, 0).is_err());
    r.save_assistant_preferences(gen_system::assistant::Preferences {
        enabled: true,
        voice: false,
    })
    .unwrap();
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    let authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    m.trusted_policy_mut()
        .set_kill(Resource::DataShare, true, 0)
        .unwrap();
    assert!(r.validate_assistant_tool(&m, &authority, 7, 0).is_err());
    m.trusted_policy_mut()
        .set_kill(Resource::DataShare, false, 0)
        .unwrap();
    r.lock(&mut m, 0).unwrap();
    assert!(r.validate_assistant_tool(&m, &authority, 7, 0).is_err());
}
#[test]
fn interrupted_mutation_survives_encrypted_remount_as_uncertain_and_never_auto_replays() {
    let (mut r, mut m, _) = fixture();
    let caller = enable(&mut r, &mut m);
    let (scope, source) = selected(&r);
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    let mut authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    let ticket = r
        .begin_assistant_mutation(&m, &mut authority, 7, 0)
        .unwrap();
    let id = ticket.id();
    let _retired_ticket = ticket;
    r.lock(&mut m, 0).unwrap();
    let mut r = Runtime::mount(r.into_device()).unwrap();
    let mut m = ApplicationManager::new();
    r.unlock(&mut m, &mut b"automation test password".to_vec(), 0)
        .unwrap();
    let journal = r.assistant_mutations().unwrap();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].id, id);
    assert_eq!(
        journal[0].outcome,
        gen_runtime::assistant::MutationOutcome::Prepared
    );
    assert!(r.pending_action().is_none());
}

#[test]
fn reviewed_action_cannot_execute_before_a_durable_intention_and_project_edits_retire_review() {
    let (mut r, mut m, target) = fixture();
    let caller = enable(&mut r, &mut m);
    let (scope, source) = selected(&r);
    let (call, permit) = reviewed(scope, "os.action", &action_json(target));
    let authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    assert!(matches!(
        r.execute_reviewed_assistant_action(&mut m, authority, 7, 0),
        Err(AppError::Denied)
    ));
    assert!(!m.get(target).unwrap().running());
    let mut project =
        gen_studio::Project::new([8; 32], "org.example.selected", "Selected").unwrap();
    let saved = r.save_project(&project, None).unwrap();
    let mut scope = scope;
    scope.project = Some(gen_app_contract::authoring::ports::ProjectRevision {
        project: saved.id,
        source_digest: saved.digest,
        revision: saved.revision,
    });
    let source = SourceContextScoped {
        source: ContextSource::Studio {
            project: saved.id,
            revision: saved.revision,
        },
        ..source
    };
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    let authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    project.revision = 2;
    project.name = Text::literal("Changed");
    r.save_project(&project, Some(1)).unwrap();
    assert_eq!(
        r.validate_assistant_tool(&m, &authority, 7, 0),
        Err(AppError::StaleInstance)
    );
}

#[test]
fn unresolved_journal_records_are_never_evicted_to_admit_more_mutations() {
    let (mut r, mut m, _) = fixture();
    let caller = enable(&mut r, &mut m);
    let (scope, source) = selected(&r);
    for _ in 0..32 {
        let (call, permit) = reviewed(
            scope,
            "os.control",
            r#"{"control":"energy-saver","enabled":true}"#,
        );
        let mut authority = r
            .authorize_assistant_tool(
                &m,
                call,
                permit,
                gen_runtime::assistant::ToolContext {
                    principal: caller,
                    source,
                    epoch: 7,
                    now_seconds: 0,
                },
            )
            .unwrap();
        let _ticket = r
            .begin_assistant_mutation(&m, &mut authority, 7, 0)
            .unwrap();
    }
    let records = r.assistant_mutations().unwrap();
    assert_eq!(records.len(), 32);
    assert!(
        records
            .iter()
            .all(|r| r.outcome == gen_runtime::assistant::MutationOutcome::Prepared)
    );
    let (call, permit) = reviewed(
        scope,
        "os.control",
        r#"{"control":"energy-saver","enabled":true}"#,
    );
    let mut authority = r
        .authorize_assistant_tool(
            &m,
            call,
            permit,
            gen_runtime::assistant::ToolContext {
                principal: caller,
                source,
                epoch: 7,
                now_seconds: 0,
            },
        )
        .unwrap();
    assert!(matches!(
        r.begin_assistant_mutation(&m, &mut authority, 7, 0),
        Err(AppError::Capacity)
    ));
    assert_eq!(r.assistant_mutations().unwrap(), records);
}
