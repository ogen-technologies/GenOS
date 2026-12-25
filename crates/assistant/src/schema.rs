//! Public role/catalogue JSON Schema for upstream constrained decoding. It
//! grants no authority: business parsing, budgets and user review still apply.
use crate::{
    Domain, Error, Result, Role,
    tools::{self, ToolKind},
};
use core::fmt::{self, Write};
use zeroize::Zeroize;
pub const SCHEMA_BYTES: usize = 32 * 1024;
const COMMANDS: &str = include_str!("schema/commands.json");
struct Buffer<'a> {
    bytes: &'a mut [u8],
    len: usize,
}
impl Write for Buffer<'_> {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self
            .len
            .checked_add(value.len())
            .filter(|end| *end <= self.bytes.len())
            .ok_or(fmt::Error)?;
        self.bytes[self.len..end].copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}
pub fn encode(role: Role, domain: Domain, bytes: &mut [u8]) -> Result<usize> {
    encode_phase(role, domain, true, bytes)
}
pub fn encode_generation(g: &crate::ports::Generation<'_>, bytes: &mut [u8]) -> Result<usize> {
    encode_phase(g.role, g.domain, g.may_finish, bytes)
}
pub fn encode_phase(
    role: Role,
    domain: Domain,
    may_finish: bool,
    bytes: &mut [u8],
) -> Result<usize> {
    if !domain.role(role) {
        bytes.zeroize();
        return Err(Error::Denied);
    }
    let mut output = Buffer { bytes, len: 0 };
    if encode_inner(role, domain, may_finish, &mut output).is_err() {
        output.bytes.zeroize();
        return Err(Error::Capacity);
    }
    Ok(output.len)
}
fn encode_inner(role: Role, domain: Domain, may_finish: bool, out: &mut impl Write) -> fmt::Result {
    out.write_str(r##"{"$schema":"https://json-schema.org/draft/2020-12/schema","$defs":"##)?;
    if tools::catalogue(role, domain).any(|tool| tool.kind == ToolKind::StudioPatch) {
        out.write_str(COMMANDS)?;
    } else {
        out.write_str("{}")?;
    }
    out.write_str(r#", "oneOf":["#)?;
    if may_finish {
        out.write_str(r#"{"type":"object","additionalProperties":false,"properties":{"schema":{"const":1},"kind":{"const":"done"},"message":{"type":"string","minLength":1,"maxLength":512}},"required":["schema","kind","message"]},"#)?;
    }
    out.write_str(r#"{"type":"object","additionalProperties":false,"properties":{"schema":{"const":1},"kind":{"const":"delegate"},"tasks":{"type":"array","minItems":1,"maxItems":15,"items":{"type":"object","additionalProperties":false,"properties":{"id":{"type":"integer","minimum":1,"maximum":15},"role":{"enum":["#)?;
    let mut first = true;
    for (candidate, name) in [
        (Role::Os, "os"),
        (Role::Studio, "studio"),
        (Role::Reviewer, "reviewer"),
    ] {
        if role.delegates(candidate) && domain.role(candidate) {
            if !first {
                out.write_char(',')?;
            }
            write!(out, "\"{name}\"")?;
            first = false;
        }
    }
    out.write_str(r#"]},"purpose":{"enum":["question","change"]},"goal":{"type":"string","minLength":1,"maxLength":512},"after":{"type":"array","maxItems":15,"items":{"type":"integer","minimum":0,"maximum":15}}},"required":["id","role","goal","after"]}}},"required":["schema","kind","tasks"]},"#)?;
    out.write_str(r#"{"type":"object","additionalProperties":false,"properties":{"schema":{"const":1},"kind":{"const":"tools"},"calls":{"type":"array","minItems":1,"maxItems":8,"items":{"oneOf":["#)?;
    for (i, tool) in tools::catalogue(role, domain).enumerate() {
        if i != 0 {
            out.write_char(',')?;
        }
        write!(
            out,
            r#"{{"type":"object","additionalProperties":false,"properties":{{"tool":{{"const":"{}"}},"intention":{{"type":"string","minLength":1,"maxLength":96}},"args":"#,
            tool.name
        )?;
        out.write_str(args(tool.kind))?;
        out.write_str(r#"},"required":["tool","intention","args"]}"#)?;
    }
    out.write_str(r#"]}}},"required":["schema","kind","calls"]}]}"#)
}
fn args(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::OsInspect => {
            r#"{"type":"object","additionalProperties":false,"properties":{"topic":{"enum":["capabilities","controls","applications","current-view"]}},"required":["topic"]}"#
        }
        ToolKind::OsNavigate => {
            r#"{"type":"object","additionalProperties":false,"properties":{"screen":{"enum":["home","applications","supervision","settings","communication"]}},"required":["screen"]}"#
        }
        ToolKind::OsControl => {
            r#"{"type":"object","additionalProperties":false,"properties":{"control":{"enum":["energy-saver","wifi","bluetooth","airplane"]},"enabled":{"type":"boolean"}},"required":["control","enabled"]}"#
        }
        ToolKind::OsAction => {
            r#"{"type":"object","additionalProperties":false,"properties":{"application":{"type":"string","pattern":"^[0-9a-f]{64}$"},"action":{"type":"integer","minimum":1,"maximum":65535},"arguments":{"type":"array","maxItems":3,"items":{"oneOf":[{"type":"string","maxLength":64},{"type":"integer","minimum":-9223372036854775808,"maximum":9223372036854775807},{"type":"boolean"}]}}},"required":["application","action","arguments"]}"#
        }
        ToolKind::StudioInspect | ToolKind::StudioValidate => {
            r#"{"type":"object","additionalProperties":false,"properties":{},"required":[]}"#
        }
        ToolKind::StudioNavigate => {
            r#"{"type":"object","additionalProperties":false,"properties":{"page":{"type":"integer","minimum":1,"maximum":4294967295}},"required":["page"]}"#
        }
        ToolKind::StudioPatch => {
            r##"{"type":"object","additionalProperties":false,"properties":{"commands":{"type":"array","minItems":1,"maxItems":8,"items":{"$ref":"#/$defs/Command"}}},"required":["commands"]}"##
        }
        ToolKind::StudioAuthoring => {
            r#"{"oneOf":[{"type":"object","additionalProperties":false,"properties":{"operation":{"const":"validate"}},"required":["operation"]},{"type":"object","additionalProperties":false,"properties":{"operation":{"const":"build"},"architecture":{"enum":["aarch64","x86_64"]}},"required":["operation","architecture"]},{"type":"object","additionalProperties":false,"properties":{"operation":{"enum":["review","submit","reconcile"]},"artifact":{"type":"string","pattern":"^[0-9a-f]{64}$"}},"required":["operation","artifact"]}]}"#
        }
    }
}
