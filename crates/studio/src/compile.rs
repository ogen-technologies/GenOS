//! Validated immutable execution plan, shared by preview and installed apps.
use crate::{expression::Expression, *};
use alloc::{string::String, vec::Vec};
use zeroize::{Zeroize, Zeroizing};
const MAGIC: &[u8; 8] = b"OGPI\0\x01\0\0";
pub struct Program {
    project: Project,
    expressions: Vec<(String, Expression)>,
}
impl Program {
    pub fn compile(project: Project) -> Result<Self> {
        validate::project(&project)?;
        let mut expressions = Vec::new();
        fn collect(value: &Binding, out: &mut Vec<(String, Expression)>) -> Result<()> {
            if let Binding::Formula(source) = value
                && !out.iter().any(|(s, _)| s == source)
            {
                out.push((source.clone(), Expression::compile(source)?));
            }
            Ok(())
        }
        fn steps(values: &[Step], out: &mut Vec<(String, Expression)>) -> Result<()> {
            for s in values {
                match s {
                    Step::Set { value, .. } | Step::Notify { body: value, .. } => {
                        collect(value, out)?
                    }
                    Step::Condition {
                        value,
                        when_true,
                        when_false,
                    } => {
                        collect(value, out)?;
                        steps(when_true, out)?;
                        steps(when_false, out)?;
                    }
                    Step::Parallel(v) => steps(v, out)?,
                    _ => {}
                }
            }
            Ok(())
        }
        for n in &project.nodes {
            for (_, b) in &n.properties {
                collect(b, &mut expressions)?;
            }
        }
        for r in &project.requests {
            collect(&r.input, &mut expressions)?;
        }
        for c in &project.controllers {
            steps(&c.steps, &mut expressions)?;
        }
        Ok(Self {
            project,
            expressions,
        })
    }
    pub fn project(&self) -> &Project {
        &self.project
    }
    pub fn owned_bytes(&self) -> usize {
        core::mem::size_of::<Self>() - core::mem::size_of::<Project>()
            + codec::owned_bytes(&self.project)
            + self.expressions.capacity()
                * core::mem::size_of::<(alloc::string::String, Expression)>()
            + self
                .expressions
                .iter()
                .map(|(source, expression)| {
                    source.capacity() + expression.owned_bytes()
                        - core::mem::size_of::<Expression>()
                })
                .sum::<usize>()
    }
    pub fn expression(&self, source: &str) -> Option<&Expression> {
        self.expressions
            .iter()
            .find(|(s, _)| s == source)
            .map(|(_, e)| e)
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = codec::encode(&self.project)?;
        bytes[..8].copy_from_slice(MAGIC);
        Ok(bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > DOCUMENT_BYTES || !bytes.starts_with(MAGIC) {
            return Err(Error::Invalid);
        }
        let mut source = Zeroizing::new(Vec::new());
        source
            .try_reserve_exact(bytes.len())
            .map_err(|_| Error::Capacity)?;
        source.extend_from_slice(bytes);
        source[..8].copy_from_slice(b"OGPJ\0\x01\0\0");
        Self::compile(codec::decode(&source)?)
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        for (source, _) in &mut self.expressions {
            source.zeroize();
        }
    }
}
