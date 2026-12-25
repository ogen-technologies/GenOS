//! Validate all static structure before dispatch, including every script line.
//! Dynamic values can fill arguments, never select commands or privileges.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Interactive,
    Script,
}

pub(super) fn interactive(line: &str) -> Result<VecDeque<Stage>> {
    admit(line, Source::Interactive)
}

pub(super) fn script(body: &str) -> Result<VecDeque<Stage>> {
    let mut script = VecDeque::new();
    for line in body.lines().filter(|line| {
        let start = line.trim_start();
        !start.is_empty() && !start.starts_with('#')
    }) {
        let steps = admit(line, Source::Script)?;
        if steps.len() + script.len() > 64 {
            return Err(Error::Capacity);
        }
        script.extend(steps);
    }
    Ok(script)
}

fn admit(line: &str, source: Source) -> Result<VecDeque<Stage>> {
    let stages = parse::program(line)?;
    for s in &stages {
        let name = s.args[0].as_str();
        let redirected = s.read.is_some() || s.write.is_some();
        if let Some((key, _)) = name.split_once('=') {
            if !parse::writable_ident(key)
                || s.args.len() != 1
                || redirected
                || s.pipe
                || s.join == Join::Pipe
            {
                return Err(Error::Syntax);
            }
            continue;
        }
        if name.contains(['$', '\x01']) {
            return Err(Error::Syntax);
        }
        let Ok(cmd) = spec(name) else {
            // Interactive "missing || fallback" still reports status 127.
            if source == Source::Script {
                return Err(Error::NotFound);
            }
            continue;
        };
        if source == Source::Script && cmd.policy != Policy::User {
            return Err(Error::Denied);
        }
        if stages.len() != 1 || redirected {
            // Of the configurable services, only projections compose as text.
            let projection = s.args.len() == 1
                || cmd.command == Command::Permissions
                    && s.args.len() == 2
                    && s.args[1].as_str() == "list";
            if matches!(cmd.policy, Policy::Direct | Policy::Admin)
                || cmd.policy == Policy::Config && !projection
            {
                return Err(Error::Denied);
            }
        }
        if cmd.command == Command::Share && s.args.iter().any(|a| a.contains('$')) {
            return Err(Error::Denied);
        }
        // Exactly the short literal shown by the trusted confirmation surface.
        if cmd.command == Command::Sudo
            && (s.args.len() < 2 || !gen_system::terminal::reviewable(line))
        {
            return Err(Error::Denied);
        }
    }
    Ok(stages)
}
