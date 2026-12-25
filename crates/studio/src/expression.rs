//! Small checked expression compiler. Source is parsed once, never eval'd.
//! Grammar: literals, $<memory-id>, + - * / == < > && || ! and parentheses.
use crate::{Error, Id, Result, Value, value::NUMBER_SCALE};
use alloc::{string::String, vec::Vec};
mod borrowed;

pub const OPERATIONS: usize = 128;
pub const STACK: usize = 32;
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Instruction {
    Constant(Value),
    Source(Id),
    Add,
    Subtract,
    Multiply,
    Divide,
    Equal,
    Less,
    Greater,
    And,
    Or,
    Not,
    Negate,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Expression {
    code: Vec<Instruction>,
    dependencies: Vec<Id>,
}
impl Expression {
    pub fn compile(source: &str) -> Result<Self> {
        if source.len() > 1024 {
            return Err(Error::Capacity);
        }
        let mut parser = Parser {
            bytes: source.as_bytes(),
            at: 0,
            code: Vec::new(),
            dependencies: Vec::new(),
            depth: 0,
        };
        parser.expression(0)?;
        parser.space();
        if parser.at != parser.bytes.len() || parser.code.is_empty() {
            return Err(Error::Invalid);
        }
        let mut height = 0usize;
        for op in &parser.code {
            match op {
                Instruction::Constant(_) | Instruction::Source(_) => height += 1,
                Instruction::Not | Instruction::Negate if height != 0 => {}
                _ if height >= 2 => height -= 1,
                _ => return Err(Error::Invalid),
            }
            if height > STACK {
                return Err(Error::Capacity);
            }
        }
        if height != 1 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            code: parser.code,
            dependencies: parser.dependencies,
        })
    }
    pub fn dependencies(&self) -> &[Id] {
        &self.dependencies
    }
    pub fn instructions(&self) -> &[Instruction] {
        &self.code
    }
    pub fn owned_bytes(&self) -> usize {
        core::mem::size_of::<Self>()
            + self.code.capacity() * core::mem::size_of::<Instruction>()
            + self.dependencies.capacity() * core::mem::size_of::<Id>()
            + self
                .code
                .iter()
                .map(|op| {
                    if let Instruction::Constant(value) = op {
                        value.bytes() - core::mem::size_of::<Value>()
                    } else {
                        0
                    }
                })
                .sum::<usize>()
    }
    pub fn evaluate(&self, mut source: impl FnMut(Id) -> Result<Value>) -> Result<Value> {
        let mut stack: [Option<Value>; STACK] = core::array::from_fn(|_| None);
        let mut len = 0;
        let result = (|| {
            for instruction in &self.code {
                let value = match instruction {
                    Instruction::Constant(v) => v.clone(),
                    Instruction::Source(id) => source(*id)?,
                    Instruction::Not => {
                        let v = stack[len - 1].take().ok_or(Error::Invalid)?;
                        len -= 1;
                        match v {
                            Value::Boolean(v) => Value::Boolean(!v),
                            _ => return Err(Error::Type),
                        }
                    }
                    Instruction::Negate => {
                        let v = stack[len - 1].take().ok_or(Error::Invalid)?;
                        len -= 1;
                        match v {
                            Value::Integer(v) => {
                                Value::Integer(v.checked_neg().ok_or(Error::Arithmetic)?)
                            }
                            Value::Decimal(v) => {
                                Value::Decimal(v.checked_neg().ok_or(Error::Arithmetic)?)
                            }
                            _ => return Err(Error::Type),
                        }
                    }
                    op => {
                        let right = stack[len - 1].take().ok_or(Error::Invalid)?;
                        let left = stack[len - 2].take().ok_or(Error::Invalid)?;
                        len -= 2;
                        binary(op, left, right)?
                    }
                };
                stack[len] = Some(value);
                len += 1;
            }
            stack[0].take().ok_or(Error::Invalid)
        })();
        for value in stack.iter_mut().flatten() {
            value.erase();
        }
        result
    }
}
fn binary(op: &Instruction, left: Value, right: Value) -> Result<Value> {
    use Instruction::*;
    if matches!(op, Equal) {
        return Ok(Value::Boolean(borrowed::values_equal(&left, &right)?));
    }
    if matches!(op, And | Or) {
        return match (left, right) {
            (Value::Boolean(a), Value::Boolean(b)) => {
                Ok(Value::Boolean(if *op == And { a && b } else { a || b }))
            }
            _ => Err(Error::Type),
        };
    }
    if let (Value::Integer(a), Value::Integer(b)) = (&left, &right) {
        let value = match op {
            Add => a.checked_add(*b),
            Subtract => a.checked_sub(*b),
            Multiply => a.checked_mul(*b),
            Divide if *b != 0 && a.checked_rem(*b) == Some(0) => a.checked_div(*b),
            Less => return Ok(Value::Boolean(a < b)),
            Greater => return Ok(Value::Boolean(a > b)),
            _ => None,
        };
        if let Some(value) = value {
            return Ok(Value::Integer(value));
        }
        if !matches!(op, Divide) {
            return Err(Error::Arithmetic);
        }
    }
    let a = left.number()?;
    let b = right.number()?;
    let scaled = match op {
        Add => i128::from(a).checked_add(i128::from(b)),
        Subtract => i128::from(a).checked_sub(i128::from(b)),
        Multiply => i128::from(a)
            .checked_mul(i128::from(b))
            .map(|v| v / i128::from(NUMBER_SCALE)),
        Divide if b != 0 => i128::from(a)
            .checked_mul(i128::from(NUMBER_SCALE))
            .map(|v| v / i128::from(b)),
        Less => return Ok(Value::Boolean(a < b)),
        Greater => return Ok(Value::Boolean(a > b)),
        _ => None,
    }
    .ok_or(Error::Arithmetic)?;
    Ok(Value::Decimal(
        i64::try_from(scaled).map_err(|_| Error::Arithmetic)?,
    ))
}
struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
    code: Vec<Instruction>,
    dependencies: Vec<Id>,
    depth: usize,
}
impl Parser<'_> {
    fn space(&mut self) {
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }
    fn push(&mut self, op: Instruction) -> Result<()> {
        if self.code.len() >= OPERATIONS {
            return Err(Error::Capacity);
        }
        self.code.push(op);
        Ok(())
    }
    fn expression(&mut self, minimum: u8) -> Result<()> {
        self.depth += 1;
        if self.depth > STACK {
            return Err(Error::Capacity);
        }
        self.space();
        match self.bytes.get(self.at).copied() {
            Some(b'(') => {
                self.at += 1;
                self.expression(0)?;
                self.space();
                if self.bytes.get(self.at) != Some(&b')') {
                    return Err(Error::Invalid);
                }
                self.at += 1;
            }
            Some(b'!') | Some(b'-') => {
                let op = self.bytes[self.at];
                self.at += 1;
                self.expression(6)?;
                self.push(if op == b'!' {
                    Instruction::Not
                } else {
                    Instruction::Negate
                })?;
            }
            Some(b'$') => {
                self.at += 1;
                let number = self.digits()?;
                let id = Id(u32::try_from(number).map_err(|_| Error::Invalid)?);
                id.validate()?;
                if !self.dependencies.contains(&id) {
                    self.dependencies.push(id);
                }
                self.push(Instruction::Source(id))?;
            }
            Some(b'0'..=b'9') => {
                let whole = i64::try_from(self.digits()?).map_err(|_| Error::Arithmetic)?;
                let value = if self.bytes.get(self.at) == Some(&b'.') {
                    self.at += 1;
                    let start = self.at;
                    let fraction = i64::try_from(self.digits()?).map_err(|_| Error::Arithmetic)?;
                    let n = self.at - start;
                    if n > 6 {
                        return Err(Error::Arithmetic);
                    }
                    Value::Decimal(
                        whole
                            .checked_mul(NUMBER_SCALE)
                            .and_then(|v| v.checked_add(fraction * 10_i64.pow((6 - n) as u32)))
                            .ok_or(Error::Arithmetic)?,
                    )
                } else {
                    Value::Integer(whole)
                };
                self.push(Instruction::Constant(value))?;
            }
            Some(b'"') => {
                self.at += 1;
                let start = self.at;
                while self.bytes.get(self.at).is_some_and(|b| *b != b'"') {
                    if matches!(self.bytes[self.at], b'\\' | 0..=31) {
                        return Err(Error::Invalid);
                    }
                    self.at += 1;
                }
                let s = core::str::from_utf8(self.bytes.get(start..self.at).ok_or(Error::Invalid)?)
                    .map_err(|_| Error::Invalid)?;
                if self.bytes.get(self.at) != Some(&b'"') {
                    return Err(Error::Invalid);
                }
                self.at += 1;
                self.push(Instruction::Constant(Value::Text(String::from(s))))?;
            }
            _ => {
                let rest = &self.bytes[self.at..];
                let (word, value) = if rest.starts_with(b"true") {
                    (4, Value::Boolean(true))
                } else if rest.starts_with(b"false") {
                    (5, Value::Boolean(false))
                } else if rest.starts_with(b"null") {
                    (4, Value::Null)
                } else {
                    return Err(Error::Invalid);
                };
                self.at += word;
                self.push(Instruction::Constant(value))?;
            }
        }
        loop {
            self.space();
            let rest = &self.bytes[self.at..];
            let found = [
                (b"||".as_slice(), 1, Instruction::Or),
                (b"&&".as_slice(), 2, Instruction::And),
                (b"==".as_slice(), 3, Instruction::Equal),
                (b"<".as_slice(), 3, Instruction::Less),
                (b">".as_slice(), 3, Instruction::Greater),
                (b"+".as_slice(), 4, Instruction::Add),
                (b"-".as_slice(), 4, Instruction::Subtract),
                (b"*".as_slice(), 5, Instruction::Multiply),
                (b"/".as_slice(), 5, Instruction::Divide),
            ]
            .into_iter()
            .find(|(token, p, _)| *p >= minimum && rest.starts_with(token));
            let Some((token, precedence, op)) = found else {
                break;
            };
            self.at += token.len();
            self.expression(precedence + 1)?;
            self.push(op)?;
        }
        self.depth -= 1;
        Ok(())
    }
    fn digits(&mut self) -> Result<u64> {
        let start = self.at;
        let mut v = 0u64;
        while let Some(b @ b'0'..=b'9') = self.bytes.get(self.at) {
            v = v
                .checked_mul(10)
                .and_then(|v| v.checked_add(u64::from(*b - b'0')))
                .ok_or(Error::Arithmetic)?;
            self.at += 1;
        }
        if self.at == start {
            Err(Error::Invalid)
        } else {
            Ok(v)
        }
    }
}
