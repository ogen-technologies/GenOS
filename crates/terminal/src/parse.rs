//! Parse a whole submission before executing anything. Expansion never creates syntax.
use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Join {
    Always,
    And,
    Or,
    Pipe,
}
pub(super) struct Stage {
    pub args: Vec<Text>,
    pub read: Option<Text>,
    pub write: Option<(Text, bool)>,
    pub join: Join,
    pub pipe: bool,
}
impl Stage {
    fn new(join: Join) -> Self {
        Self {
            args: Vec::new(),
            read: None,
            write: None,
            join,
            pipe: false,
        }
    }
}
enum Redirect {
    Read,
    Write(bool),
}
fn word(stage: &mut Stage, value: &mut Option<Text>, redir: &mut Option<Redirect>) -> Result<()> {
    if let Some(value) = value.take() {
        match redir.take() {
            Some(Redirect::Read) if stage.read.is_none() && stage.join != Join::Pipe => {
                stage.read = Some(value)
            }
            Some(Redirect::Write(a)) if stage.write.is_none() => stage.write = Some((value, a)),
            None if stage.args.len() < 32 => stage.args.push(value),
            _ => return Err(Error::Syntax),
        }
    }
    Ok(())
}
/// Completion and execution must agree about quoting, escapes and operators.
/// Only the final word may be incomplete while editing.
struct Scan {
    stages: VecDeque<Stage>,
    stage: Stage,
    value: Option<Text>,
    start: usize,
    redirect: Option<Redirect>,
    quoted: bool,
}
fn scan(line: &str) -> Result<Scan> {
    if line.len() > LINE || !safe(line) {
        return Err(Error::Syntax);
    }
    let mut stages = VecDeque::new();
    let mut stage = Stage::new(Join::Always);
    let mut value = None;
    let mut redirect = None;
    let mut quote = None;
    let mut start = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if value.is_none() {
            start = i;
        }
        if c == '\\' && quote != Some('\'') {
            let (_, c) = chars.next().ok_or(Error::Syntax)?;
            value
                .get_or_insert_with(empty)
                .push(if c == '$' { '\x01' } else { c });
        } else if let Some(q) = quote {
            if c == q {
                quote = None
            } else {
                value
                    .get_or_insert_with(empty)
                    .push(if q == '\'' && c == '$' { '\x01' } else { c });
            }
        } else if c == '\'' || c == '"' {
            quote = Some(c);
            value.get_or_insert_with(empty);
        } else if c.is_whitespace() {
            word(&mut stage, &mut value, &mut redirect)?;
        } else if matches!(c, ';' | '|' | '&' | '<' | '>') {
            word(&mut stage, &mut value, &mut redirect)?;
            if redirect.is_some() {
                return Err(Error::Syntax);
            }
            if c == '<' || c == '>' {
                redirect = Some(if c == '<' {
                    Redirect::Read
                } else {
                    Redirect::Write(chars.next_if(|(_, ch)| *ch == '>').is_some())
                });
                continue;
            }
            let join = match c {
                ';' => Join::Always,
                '|' if chars.next_if(|(_, ch)| *ch == '|').is_some() => Join::Or,
                '|' => Join::Pipe,
                '&' if chars.next_if(|(_, ch)| *ch == '&').is_some() => Join::And,
                _ => return Err(Error::Syntax),
            };
            stage.pipe = join == Join::Pipe;
            if stage.args.is_empty() || (stage.pipe && stage.write.is_some()) || stages.len() >= 31
            {
                return Err(Error::Syntax);
            }
            stages.push_back(stage);
            stage = Stage::new(join);
        } else {
            value.get_or_insert_with(empty).push(c);
        }
    }
    Ok(Scan {
        stages,
        stage,
        value,
        start,
        redirect,
        quoted: quote.is_some(),
    })
}
pub(super) enum Completion {
    Command,
    Application,
    File,
}
pub(super) fn completion(line: &str) -> Result<(&str, Text, Completion)> {
    let Scan {
        stage,
        value,
        start,
        redirect,
        ..
    } = scan(line)?;
    let kind = if redirect.is_some() {
        Completion::File
    } else {
        match stage.args.last().map(|word| word.as_str()) {
            None | Some("sudo" | "help" | "man") => Completion::Command,
            Some("open" | "close" | "grant" | "revoke") => Completion::Application,
            _ => Completion::File,
        }
    };
    let prefix = if value.is_some() {
        &line[..start]
    } else {
        line
    };
    Ok((prefix, value.unwrap_or_else(empty), kind))
}
pub(super) fn program(line: &str) -> Result<VecDeque<Stage>> {
    let Scan {
        mut stages,
        mut stage,
        mut value,
        mut redirect,
        quoted,
        ..
    } = scan(line)?;
    word(&mut stage, &mut value, &mut redirect)?;
    if quoted || stage.args.is_empty() || redirect.is_some() {
        return Err(Error::Syntax);
    }
    stages.push_back(stage);
    Ok(stages)
}
pub(super) fn writable_ident(name: &str) -> bool {
    !matches!(name, "PWD" | "USER" | "HOME")
        && name.len() <= 32
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
impl Session {
    pub(super) fn expand(&self, s: &str) -> Result<Text> {
        let mut out = empty();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '$' {
                out.push(if c == '\x01' { '$' } else { c })
            } else if chars.next_if_eq(&'?').is_some() {
                write!(out, "{}", self.code).map_err(|_| Error::Capacity)?
            } else {
                let mut name = empty();
                while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    name.push(c)
                }
                out.push_str(match name.as_str() {
                    "" => "$",
                    "HOME" => "/home",
                    "PWD" => self.cwd.as_str(),
                    "USER" => "user",
                    _ => self
                        .vars
                        .iter()
                        .find(|(k, _)| **k == *name)
                        .map_or("", |(_, v)| v.as_str()),
                });
            }
            if out.len() > LINE {
                return Err(Error::Capacity);
            }
        }
        Ok(out)
    }
    pub(super) fn path(&self, arg: &str) -> Result<Text> {
        if arg.is_empty() || !safe(arg) {
            return Err(Error::Path);
        }
        let (root, tail) = if arg == "~" || arg.starts_with("~/") {
            ("/home", &arg[1..])
        } else if arg.starts_with('/') {
            ("", arg)
        } else {
            (self.cwd.as_str(), arg)
        };
        let mut out = text(root);
        for part in tail.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    let split = out.rfind('/').unwrap_or(0);
                    out.truncate(split)
                }
                _ if part.len() <= 64 && !part.starts_with(' ') && !part.ends_with(' ') => {
                    if out.as_str() == "/" {
                        out.clear()
                    }
                    out.push('/');
                    out.push_str(part);
                }
                _ => return Err(Error::Path),
            }
            if out.len() > PATH {
                return Err(Error::Path);
            }
        }
        if out.is_empty() {
            out.push('/')
        }
        Ok(out)
    }
}
