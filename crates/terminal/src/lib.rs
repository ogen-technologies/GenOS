//! Native, bounded command language. One stage per service turn. No privileged executor.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
use alloc::{collections::VecDeque, string::String, vec::Vec};
use core::fmt::Write;
use gen_system::terminal::{Administrative, FileOp as F, LINE, Navigation, PATH};
use zeroize::Zeroizing;
mod admission;
mod commands;
mod completion;
mod parse;
pub use commands::{COMMANDS, Command, Policy, Spec};
use commands::{help, spec};
use parse::{Join, Stage};

pub type Text = Zeroizing<String>;
pub fn empty() -> Text {
    Zeroizing::new(String::new())
}
pub fn text(s: &str) -> Text {
    Zeroizing::new(String::from(s))
}
pub const MAX_OUTPUT: usize = 16384;
use gen_system::terminal::visible_literal as safe;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Syntax,
    Denied,
    NotFound,
    Unavailable,
    Path,
    Capacity,
    Busy,
    Storage,
    Cancelled,
}
impl Error {
    pub fn message(self) -> &'static str {
        match self {
            Self::Syntax => "Syntaxe incorrecte. Utilisez help <commande>.",
            Self::Denied => "Opération refusée. Les modifications protégées exigent sudo.",
            Self::NotFound => "Commande, fichier ou application introuvable.",
            Self::Unavailable => "Fonction indisponible sur ce système.",
            Self::Path => "Chemin ou type de fichier incorrect.",
            Self::Capacity => "Limite atteinte. Aucune sortie tronquée ne sera écrite.",
            Self::Busy => "Service occupé. Réessayez plus tard.",
            Self::Storage => "Erreur de stockage.",
            Self::Cancelled => "Opération interrompue.",
        }
    }
}
pub type Result<T> = core::result::Result<T, Error>;
pub trait Host {
    fn file(&mut self, op: F<'_>) -> Result<Text>;
    fn system(&mut self, cmd: Command, args: &[&str]) -> Result<Output>;
    /// Resolves an exact operation for trusted review. Must have no side effects.
    fn review(&mut self, cmd: Command, args: &[&str]) -> Result<Administrative>;
    fn current(&self) -> bool {
        true
    }
}
pub enum Output {
    Text(Text),
    Navigate(Navigation),
    Review(Administrative),
    Clear,
}
pub enum Step {
    Pending,
    Output(Output),
    Error(Error),
    Done(i32),
}
pub struct Session {
    cwd: Text,
    vars: Vec<(Text, Text)>,
    history: VecDeque<Text>,
    stages: VecDeque<Stage>,
    script: bool,
    pipe: Text,
    code: i32,
    skip: bool,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            cwd: text("/home"),
            vars: Vec::new(),
            history: VecDeque::new(),
            stages: VecDeque::new(),
            script: false,
            pipe: empty(),
            code: 0,
            skip: false,
        }
    }
}
impl Session {
    pub fn cwd(&self) -> &str {
        &self.cwd
    }
    pub fn start(&mut self, line: &str) -> Result<()> {
        if !self.stages.is_empty() {
            return Err(Error::Busy);
        }
        let stages = admission::interactive(line)?;
        if !matches!(stages[0].args[0].as_str(), "sudo" | "history") {
            if self.history.len() == gen_system::terminal::HISTORY {
                self.history.pop_front();
            }
            self.history.push_back(text(line));
        }
        self.stages = stages;
        self.script = false;
        self.skip = false;
        Ok(())
    }
    pub fn stop(&mut self, code: i32) {
        self.stages.clear();
        self.pipe = empty();
        self.code = code;
        self.skip = false;
    }
    pub fn step(&mut self, host: &mut impl Host) -> Step {
        let Some(stage) = self.stages.pop_front() else {
            return Step::Done(self.code);
        };
        if !host.current() {
            self.stop(130);
            return Step::Error(Error::Cancelled);
        }
        if stage.join != Join::Pipe {
            self.skip = match stage.join {
                Join::And => self.code != 0,
                Join::Or => self.code == 0,
                _ => false,
            };
        }
        if self.skip {
            return Step::Pending;
        }
        let result = self.execute(host, stage);
        match result {
            Ok((out, status)) => {
                self.code = status;
                if status != 0 {
                    self.stop_unhandled_script();
                }
                match out {
                    Output::Text(s) if s.is_empty() => Step::Pending,
                    _ => Step::Output(out),
                }
            }
            Err(e) => {
                self.code = match e {
                    Error::NotFound => 127,
                    Error::Denied => 126,
                    Error::Syntax => 2,
                    _ => 1,
                };
                self.pipe = empty();
                self.skip = true;
                self.stop_unhandled_script();
                Step::Error(e)
            }
        }
    }
    /// A failed stage skips the rest of its pipeline and any && branch.
    /// A following || handles that failure only in the same command chain.
    fn stop_unhandled_script(&mut self) {
        if self.script
            && !self
                .stages
                .iter()
                .take_while(|s| s.join != Join::Always)
                .any(|s| s.join == Join::Or)
        {
            self.stages.clear()
        }
    }
    fn execute(&mut self, host: &mut impl Host, stage: Stage) -> Result<(Output, i32)> {
        let mut input = core::mem::replace(&mut self.pipe, empty());
        let words = stage
            .args
            .iter()
            .map(|s| self.expand(s))
            .collect::<Result<Vec<_>>>()?;
        let parts = words.iter().map(|s| s.as_str()).collect::<Vec<_>>();
        let name = parts[0];
        let args = &parts[1..];
        if args.is_empty()
            && let Some((key, value)) = name.split_once('=')
        {
            if stage.read.is_some()
                || stage.write.is_some()
                || stage.pipe
                || stage.join == Join::Pipe
            {
                return Err(Error::Syntax);
            }
            self.set(key, value)?;
            return Ok((Output::Text(empty()), 0));
        }
        let cmd = spec(name)?;
        if self.script && cmd.policy != Policy::User {
            return Err(Error::Denied);
        }
        if cmd.command == Command::Sudo {
            let (target, params) = args.split_first().ok_or(Error::Syntax)?;
            let target = spec(target)?;
            if !target.admin(params) {
                return Err(Error::Denied);
            }
            return host
                .review(target.command, params)
                .map(|op| (Output::Review(op), 0));
        }
        if cmd.admin(args) {
            return Err(Error::Denied);
        }
        if let Some(s) = stage.read {
            let path = self.path(&self.expand(&s)?)?;
            input = read_path(host, &path, F::Read(&path))?;
        }
        let result = self.call(host, cmd.command, args, &input)?;
        let Output::Text(s) = result else {
            if self.script || stage.pipe || stage.join == Join::Pipe || stage.write.is_some() {
                return Err(Error::Denied);
            }
            return Ok((result, 0));
        };
        if s.len() > MAX_OUTPUT {
            return Err(Error::Capacity);
        }
        if !host.current() {
            return Err(Error::Cancelled);
        }
        // No matches is a successful filter operation with status 1. Its
        // empty output is still valid input to a pipeline or a redirection.
        let status = i32::from(cmd.command == Command::Grep && s.is_empty() && !stage.pipe);
        if let Some((dest, append)) = stage.write {
            let path = self.path(&self.expand(&dest)?)?;
            host.file(F::Write(&path, &s, append))?;
        } else if stage.pipe {
            self.pipe = s
        } else {
            return Ok((Output::Text(s), status));
        }
        Ok((Output::Text(empty()), status))
    }
    fn set(&mut self, key: &str, value: &str) -> Result<()> {
        if !parse::writable_ident(key) {
            return Err(Error::Syntax);
        }
        if let Some((_, v)) = self.vars.iter_mut().find(|(k, _)| k.as_str() == key) {
            *v = text(value)
        } else if self.vars.len() < 16 {
            self.vars.push((text(key), text(value)))
        } else {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    fn call(
        &mut self,
        h: &mut impl Host,
        cmd: Command,
        args: &[&str],
        stdin: &str,
    ) -> Result<Output> {
        use Command::*;
        let mut out = empty();
        match (cmd, args) {
            (Help, []) => out = help(None)?,
            (Help | Man, [name]) => out = help(Some(name))?,
            (History, []) => {
                let mut size = 0;
                let count = self
                    .history
                    .iter()
                    .rev()
                    .take_while(|line| {
                        size += line.len() + 5;
                        size <= MAX_OUTPUT
                    })
                    .count();
                for (i, line) in self
                    .history
                    .iter()
                    .enumerate()
                    .skip(self.history.len() - count)
                {
                    writeln!(out, "{:>2}  {}", i + 1, line.as_str()).unwrap()
                }
            }
            (Clear, []) => return Ok(Output::Clear),
            (Exit, []) => return Ok(Output::Navigate(Navigation::Exit)),
            (Terminal, []) => return Ok(Output::Navigate(Navigation::Fullscreen)),
            (Desktop, []) => return Ok(Output::Navigate(Navigation::Desktop)),
            (Privacy, []) => return Ok(Output::Navigate(Navigation::Privacy)),
            (Lock, []) => return Ok(Output::Navigate(Navigation::Lock)),
            (Whoami, []) => out.push_str("user\n"),
            (Id, []) => out.push_str("user · session locale · root inactif\n"),
            (Echo, _) => {
                for (i, s) in args.iter().enumerate() {
                    if i > 0 {
                        out.push(' ')
                    }
                    out.push_str(s)
                }
                out.push('\n')
            }
            (Set, [key, value]) => self.set(key, value)?,
            (Pwd, []) => writeln!(out, "{}", self.cwd.as_str()).unwrap(),
            (Cd | Ls | Tree, [] | [_]) => {
                let p =
                    self.path(
                        args.first()
                            .copied()
                            .unwrap_or(if cmd == Cd { "~" } else { "." }),
                    )?;
                let op = match cmd {
                    Cd => F::Directory(&p),
                    Ls => F::List(&p),
                    _ => F::Tree(&p),
                };
                out = read_path(h, &p, op)?;
                if cmd == Cd {
                    self.cwd = p
                }
            }
            (Share, [file, bundle]) => {
                let path = self.path(file)?;
                return h.system(cmd, &[&path, bundle]);
            }
            (Mkdir | Touch | Rm | Stat, [arg]) => {
                let p = self.path(arg)?;
                out = match cmd {
                    Mkdir => h.file(F::Mkdir(&p)),
                    Touch => h.file(F::Touch(&p)),
                    Rm => h.file(F::Remove(&p)),
                    _ => read_path(h, &p, F::Stat(&p)),
                }?
            }
            (Cp | Mv, [a, b]) => {
                let (a, b) = (self.path(a)?, self.path(b)?);
                out = h.file(if cmd == Cp {
                    F::Copy(&a, &b)
                } else {
                    F::Move(&a, &b)
                })?
            }
            (Run, [file]) if file.ends_with(".ogen") => {
                let path = self.path(file)?;
                let body = h.file(F::Read(&path))?;
                let script = admission::script(&body)?;
                self.script = true;
                self.stages = script;
            }
            (Grep | Head | Tail | Wc | Cat | Sort, _) => {
                let (count, pattern, rest) = match (cmd, args) {
                    (Grep, [pattern, rest @ ..]) => (0, *pattern, rest),
                    (Grep, []) => return Err(Error::Syntax),
                    (Head | Tail, ["-n", n, rest @ ..]) => {
                        (n.parse::<usize>().map_err(|_| Error::Syntax)?, "", rest)
                    }
                    _ => (10, "", args),
                };
                let source;
                let data = match rest {
                    [] => stdin,
                    [arg] => {
                        let path = self.path(arg)?;
                        source = read_path(h, &path, F::Read(&path))?;
                        source.as_str()
                    }
                    _ => return Err(Error::Syntax),
                };
                match cmd {
                    Cat => out.push_str(data),
                    Wc => writeln!(
                        out,
                        "{} {} {}",
                        data.lines().count(),
                        data.split_whitespace().count(),
                        data.len()
                    )
                    .unwrap(),
                    Head => {
                        for s in data.lines().take(count) {
                            writeln!(out, "{s}").unwrap()
                        }
                    }
                    Tail => {
                        for s in data
                            .lines()
                            .skip(data.lines().count().saturating_sub(count))
                        {
                            writeln!(out, "{s}").unwrap()
                        }
                    }
                    Grep => {
                        for s in data.lines().filter(|s| s.contains(pattern)) {
                            writeln!(out, "{s}").unwrap()
                        }
                    }
                    _ => {
                        if data.lines().count() > 2048 {
                            return Err(Error::Capacity);
                        }
                        let mut lines = data.lines().collect::<Vec<_>>();
                        lines.sort_unstable();
                        for s in lines {
                            writeln!(out, "{s}").unwrap()
                        }
                    }
                }
            }
            (
                Status | Uname | Uptime | Date | Version | Hardware | Cpu | Memory | Gpu | Display
                | Battery | Apps | Ps | Top | Settings | Network | Audit | Power,
                [],
            )
            | (Open | Close, [_])
            | (Permissions, ["list"] | [])
            | (Service | Energy, [])
            | (Wifi | Bluetooth | Usb, [] | ["settings"]) => return h.system(cmd, args),
            _ => return Err(Error::Syntax),
        }
        Ok(Output::Text(out))
    }
}
fn read_path(host: &mut impl Host, path: &str, op: F<'_>) -> Result<Text> {
    use Command::*;
    let entries = match path {
        "/" => Some("home/\ntmp/\napps/\nsys/\nproc/\n"),
        "/sys" => Some("hardware\ncpu\nmemory\ngpu\ndisplay\nbattery\nnetwork\n"),
        "/proc" => Some("tasks\nuptime\n"),
        "/apps" => Some("installed\n"),
        _ => None,
    };
    if let Some(children) = entries {
        return match op {
            F::List(_) | F::Tree(_) => Ok(text(children)),
            F::Directory(_) => Ok(empty()),
            F::Stat(_) => Ok(text("dossier virtuel\n")),
            _ => Err(Error::Path),
        };
    }
    let cmd = match path {
        "/proc/tasks" => Ps,
        "/proc/uptime" => Uptime,
        "/apps/installed" => Apps,
        "/sys/hardware" => Hardware,
        "/sys/cpu" => Cpu,
        "/sys/memory" => Memory,
        "/sys/gpu" => Gpu,
        "/sys/display" => Display,
        "/sys/battery" => Battery,
        "/sys/network" => Network,
        _ => return host.file(op),
    };
    match op {
        F::Read(_) => {
            if let Output::Text(data) = host.system(cmd, &[])? {
                Ok(data)
            } else {
                Err(Error::Unavailable)
            }
        }
        F::Stat(_) => Ok(text("projection en lecture seule\n")),
        _ => Err(Error::Path),
    }
}
#[cfg(test)]
mod tests;
