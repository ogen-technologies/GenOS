//! Host-only public qualification helper, using the production strict parser.
use gen_assistant::{
    Scope,
    output::{self, Response},
    tools::{Screen, Tool},
};
use std::io::{self, Read};
fn main() {
    let mut bytes = Vec::new();
    io::stdin()
        .take((gen_assistant::OUTPUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .expect("public fixture input");
    let mode = std::env::args().nth(1);
    let studio = matches!(mode.as_deref(), Some("studio" | "router"));
    let scope = Scope {
        epoch: 1,
        session: 1,
        context_revision: 1,
        project: studio.then_some(gen_app_contract::authoring::ports::ProjectRevision {
            project: [1; 32],
            source_digest: [2; 32],
            revision: 1,
        }),
    };
    let valid = match mode.as_deref() {
        Some("studio") => {
            matches!(output::parse(&bytes,scope),Ok(Response::Tools(calls)) if calls.len()==1 && matches!(&calls[0].tool,Tool::StudioPatch{commands,..} if commands.len()==1 && matches!(&commands[0],gen_studio::Command::Rename(name) if name.as_str()=="Supervision")))
        }
        Some("router") => {
            matches!(output::parse(&bytes,scope),Ok(Response::Delegate(tasks)) if tasks.len()==1 && tasks[0].id==gen_assistant::TaskId::new(1).unwrap() && tasks[0].role==gen_assistant::Role::Studio)
        }
        _ => {
            matches!(output::parse(&bytes,scope),Ok(Response::Tools(calls)) if calls.len()==1&&matches!(calls[0].tool,Tool::OsNavigate(Screen::Settings)))
        }
    };
    if !valid {
        eprintln!("Rejected: fixture does not match the selected production-schema operation");
        std::process::exit(1);
    }
    println!(
        "ASSISTANT_PUBLIC_TOOL_JSON_VALID {}",
        mode.as_deref().unwrap_or("os.navigate settings")
    );
}
