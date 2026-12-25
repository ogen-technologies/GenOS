//! The same checked scalar operations with borrowed source/constant values.
//! A layout reflow can evaluate text/array equality without cloning the values.
use super::*;
use alloc::borrow::Cow;
pub(super) fn values_equal(left: &Value, right: &Value) -> Result<bool> {
    fn compare(left: &Value, right: &Value, depth: usize, items: &mut usize) -> Result<bool> {
        *items = items.checked_add(1).ok_or(Error::Capacity)?;
        if depth > crate::value::VALUE_DEPTH || *items > crate::value::VALUE_ITEMS {
            return Err(Error::Capacity);
        }
        let number = |value: &Value| match value {
            Value::Integer(n) => Some(i128::from(*n) * i128::from(NUMBER_SCALE)),
            Value::Decimal(n) => Some(i128::from(*n)),
            _ => None,
        };
        if let (Some(a), Some(b)) = (number(left), number(right)) {
            return Ok(a == b);
        }
        match (left, right) {
            (Value::Array(a), Value::Array(b)) => {
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (a, b) in a.iter().zip(b) {
                    if !compare(a, b, depth + 1, items)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Value::Object(a), Value::Object(b)) => {
                if a.len() != b.len() {
                    return Ok(false);
                }
                for ((ak, av), (bk, bv)) in a.iter().zip(b) {
                    if ak != bk || !compare(av, bv, depth + 1, items)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(left == right),
        }
    }
    compare(left, right, 0, &mut 0)
}
fn binary_value<'a>(
    instruction: &Instruction,
    left: Cow<'a, Value>,
    right: Cow<'a, Value>,
) -> Result<Cow<'a, Value>> {
    if matches!(instruction, Instruction::Equal) {
        return Ok(Cow::Owned(Value::Boolean(values_equal(
            left.as_ref(),
            right.as_ref(),
        )?)));
    }
    if matches!(instruction, Instruction::And | Instruction::Or) {
        let (Value::Boolean(a), Value::Boolean(b)) = (left.as_ref(), right.as_ref()) else {
            return Err(Error::Type);
        };
        return Ok(Cow::Owned(Value::Boolean(
            if matches!(instruction, Instruction::And) {
                *a && *b
            } else {
                *a || *b
            },
        )));
    }
    let scalar = |value: &Value| match value {
        Value::Integer(n) => Ok(Value::Integer(*n)),
        Value::Decimal(n) => Ok(Value::Decimal(*n)),
        _ => Err(Error::Type),
    };
    super::binary(instruction, scalar(left.as_ref())?, scalar(right.as_ref())?).map(Cow::Owned)
}
impl Expression {
    /// Fixed stack32, immutable constants/sources. Errors and arithmetic limits
    /// match `evaluate`; the returned owner is borrowed whenever possible.
    pub fn evaluate_borrowed<'a>(
        &'a self,
        mut source: impl FnMut(Id) -> Result<&'a Value>,
    ) -> Result<Cow<'a, Value>> {
        let mut stack: [Option<Cow<'a, Value>>; STACK] = core::array::from_fn(|_| None);
        let mut len = 0usize;
        for instruction in &self.code {
            let value = match instruction {
                Instruction::Constant(value) => Cow::Borrowed(value),
                Instruction::Source(id) => Cow::Borrowed(source(*id)?),
                Instruction::Not | Instruction::Negate => {
                    len = len.checked_sub(1).ok_or(Error::Invalid)?;
                    let value = stack[len].take().ok_or(Error::Invalid)?;
                    Cow::Owned(match (instruction, value.as_ref()) {
                        (Instruction::Not, Value::Boolean(value)) => Value::Boolean(!value),
                        (Instruction::Negate, Value::Integer(value)) => {
                            Value::Integer(value.checked_neg().ok_or(Error::Arithmetic)?)
                        }
                        (Instruction::Negate, Value::Decimal(value)) => {
                            Value::Decimal(value.checked_neg().ok_or(Error::Arithmetic)?)
                        }
                        _ => return Err(Error::Type),
                    })
                }
                instruction => {
                    len = len.checked_sub(1).ok_or(Error::Invalid)?;
                    let right = stack[len].take().ok_or(Error::Invalid)?;
                    len = len.checked_sub(1).ok_or(Error::Invalid)?;
                    let left = stack[len].take().ok_or(Error::Invalid)?;
                    binary_value(instruction, left, right)?
                }
            };
            *stack.get_mut(len).ok_or(Error::Capacity)? = Some(value);
            len += 1;
        }
        if len != 1 {
            return Err(Error::Invalid);
        }
        stack[0].take().ok_or(Error::Invalid)
    }
}
