//! Public fixture, encoded through the same Generation and production encoder.
use gen_assistant::{
    context::{Context, Fact, Origin},
    ports::*,
    *,
};
use gen_system::assistant::{
    Budget, Consent, Environment, Execution, Isolation, Requirements, WorkLease,
};
struct Capture {
    stamp: Option<Stamp>,
    written: bool,
    role: Role,
}
impl Inference for Capture {
    fn loaded_model(&self) -> Option<Model> {
        Some(Model::Qwen35SmallQ4Km)
    }
    fn requirements(&self) -> Requirements {
        Requirements {
            memory_bytes: 600_000_000,
            cpu_millis_per_second: 100,
            execution: Execution::Cpu,
            voice: false,
            max_step_us: 1000,
        }
    }
    fn isolation(&self) -> Isolation {
        Isolation::UserTask
    }
    fn cpu_time_us(&self) -> u64 {
        0
    }
    fn submit(&mut self, g: &Generation<'_>, _: WorkLease) -> Result<InferenceId> {
        self.stamp = Some(g.stamp);
        if g.role == self.role {
            let mut bytes = vec![0; OUTPUT_BYTES];
            let n = prompt::encode(g, &mut bytes)?;
            print!("{}", std::str::from_utf8(&bytes[..n]).unwrap());
            self.written = true;
        }
        Ok(InferenceId(1))
    }
    fn poll(&mut self, _: InferenceId, _: WorkLease, out: &mut [u8]) -> Result<InferencePoll> {
        let text=br#"{"schema":1,"kind":"delegate","tasks":[{"id":1,"role":"studio","goal":"Renommer le projet Selection en Supervision","after":[]}]}"#;
        out[..text.len()].copy_from_slice(text);
        Ok(InferencePoll::Complete {
            stamp: self.stamp.unwrap(),
            bytes: text.len(),
        })
    }
    fn cancel(&mut self, _: InferenceId) -> Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
    fn poll_cancel(&mut self, _: InferenceId) -> Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
    fn suspend(&mut self, _: InferenceId) -> Result<()> {
        Ok(())
    }
}
struct NoTools;
impl ToolBroker for NoTools {
    fn submit(&mut self, _: tools::ToolRequest<'_>, _: tools::Permit) -> Result<ToolId> {
        Err(Error::Unavailable)
    }
    fn poll(&mut self, _: ToolId) -> Result<ToolPoll> {
        Err(Error::Unavailable)
    }
    fn cancel(&mut self, _: ToolId) -> Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
    fn poll_cancel(&mut self, _: ToolId) -> Result<Cancellation> {
        Ok(Cancellation::Complete)
    }
}
fn main() {
    let scope = Scope {
        epoch: 1,
        session: 1,
        context_revision: 1,
        project: Some(gen_app_contract::authoring::ports::ProjectRevision {
            project: [1; 32],
            source_digest: [2; 32],
            revision: 1,
        }),
    };
    let mut context = Context::new(scope).unwrap();
    context.push(Fact{domain:Domain::Studio,origin:Origin::UserSelected,key:Words::new("selected-project").unwrap(),value:Words::new("id=0101010101010101010101010101010101010101010101010101010101010101; revision=1; name=Selection; page1 id=1 root2; node2 component=column; provider3=Default").unwrap()}).unwrap();
    let mut actor = Orchestrator::new(Model::Qwen35SmallQ4Km);
    actor
        .begin_with_purpose(
            context,
            Domain::Studio,
            "Renomme le projet sélectionné Selection en Supervision",
            Purpose::Change,
            0,
        )
        .unwrap();
    let mut capture = Capture {
        stamp: None,
        written: false,
        role: if std::env::args().nth(1).as_deref() == Some("router") {
            Role::Router
        } else {
            Role::Studio
        },
    };
    for now_ms in 0..40 {
        while actor.take_event().is_some() {}
        actor
            .advance(
                &mut capture,
                &mut NoTools,
                scope,
                Environment {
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
                    security_epoch: 1,
                    now_ms,
                },
            )
            .unwrap();
        if capture.written {
            return;
        }
    }
    panic!("fixture prompt not encoded");
}
