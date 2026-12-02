use crate::{Code, Type, Value};

macro_rules! words {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Prim {
            $($variant),+
        }

        impl Prim {
            pub(crate) fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }

            pub(crate) fn names() -> &'static [&'static str] {
                &[$($name),+]
            }
        }
    };
}

words! {
    Dup => "dup", Drop => "drop", Swap => "swap", Over => "over", Rot => "rot",
    Add => "+", Sub => "-", Mul => "*", Div => "/", Mod => "mod", Negate => "negate",
    Lt => "<", Le => "<=", Gt => ">", Ge => ">=", Eq => "=", Ne => "<>",
    And => "and", Or => "or", Not => "not", Print => ".",
}

enum Effect {
    Shuffle {
        inputs: usize,
        outputs: usize,
    },
    Typed {
        inputs: &'static [Type],
        outputs: &'static [Type],
    },
}

impl Effect {
    fn arity(&self) -> (usize, usize) {
        match self {
            Self::Shuffle { inputs, outputs } => (*inputs, *outputs),
            Self::Typed { inputs, outputs } => (inputs.len(), outputs.len()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct TypeError {
    pub code: Code,
    pub expected: Vec<Type>,
    pub actual: Vec<Type>,
}

impl Prim {
    fn effect(self) -> Effect {
        use Effect::{Shuffle, Typed};
        use Type::{Bool, I64};

        match self {
            Self::Dup => Shuffle {
                inputs: 1,
                outputs: 2,
            },
            Self::Drop => Shuffle {
                inputs: 1,
                outputs: 0,
            },
            Self::Swap => Shuffle {
                inputs: 2,
                outputs: 2,
            },
            Self::Over => Shuffle {
                inputs: 2,
                outputs: 3,
            },
            Self::Rot => Shuffle {
                inputs: 3,
                outputs: 3,
            },
            Self::Add | Self::Sub | Self::Mul | Self::Div | Self::Mod => Typed {
                inputs: &[I64, I64],
                outputs: &[I64],
            },
            Self::Negate => Typed {
                inputs: &[I64],
                outputs: &[I64],
            },
            Self::Lt | Self::Le | Self::Gt | Self::Ge | Self::Eq | Self::Ne => Typed {
                inputs: &[I64, I64],
                outputs: &[Bool],
            },
            Self::And | Self::Or => Typed {
                inputs: &[Bool, Bool],
                outputs: &[Bool],
            },
            Self::Not => Typed {
                inputs: &[Bool],
                outputs: &[Bool],
            },
            Self::Print => Typed {
                inputs: &[I64],
                outputs: &[],
            },
        }
    }

    pub(crate) fn barrier(self) -> bool {
        matches!(self, Self::Div | Self::Mod | Self::Print)
    }

    pub(crate) fn growth(self) -> usize {
        let (inputs, outputs) = self.effect().arity();
        outputs.saturating_sub(inputs)
    }

    pub(crate) fn check(self, stack: &mut Vec<Type>) -> Result<(), TypeError> {
        let effect = self.effect();
        let (inputs, _) = effect.arity();
        let expected = match effect {
            Effect::Typed { inputs, .. } => inputs,
            Effect::Shuffle { .. } => &[],
        };
        let base = stack.len().checked_sub(inputs).ok_or_else(|| TypeError {
            code: Code::StackUnderflow,
            expected: expected.to_vec(),
            actual: stack.clone(),
        })?;

        match effect {
            Effect::Shuffle { .. } => {
                self.shuffle(stack, base);
            }
            Effect::Typed { inputs, outputs } => {
                let actual = &stack[base..];
                if actual != inputs {
                    return Err(TypeError {
                        code: Code::TypeMismatch,
                        expected: inputs.to_vec(),
                        actual: actual.to_vec(),
                    });
                }
                stack.truncate(base);
                stack.extend_from_slice(outputs);
            }
        }
        Ok(())
    }

    pub(crate) fn run(
        self,
        stack: &mut Vec<Value>,
        output: &mut String,
        output_limit: usize,
        operand_limit: usize,
    ) -> Result<(), Code> {
        let effect = self.effect();
        let (inputs, outputs) = effect.arity();
        let base = stack
            .len()
            .checked_sub(inputs)
            .ok_or(Code::StackUnderflow)?;
        if outputs > inputs {
            if base
                .checked_add(outputs)
                .is_none_or(|depth| depth > operand_limit)
            {
                return Err(Code::StackLimit);
            }
            stack
                .try_reserve(outputs - inputs)
                .map_err(|_| Code::EngineResourceLimit)?;
        }

        if let Effect::Shuffle { .. } = effect {
            self.shuffle(stack, base);
            return Ok(());
        }

        use Value::{Bool, I64};
        let result = match (self, &stack[base..]) {
            (Self::Add, [I64(a), I64(b)]) => I64(a.wrapping_add(*b)),
            (Self::Sub, [I64(a), I64(b)]) => I64(a.wrapping_sub(*b)),
            (Self::Mul, [I64(a), I64(b)]) => I64(a.wrapping_mul(*b)),
            (Self::Div | Self::Mod, [I64(_), I64(0)]) => return Err(Code::DivisionByZero),
            (Self::Div, [I64(a), I64(b)]) => I64(a.checked_div(*b).ok_or(Code::IntegerOverflow)?),
            (Self::Mod, [I64(a), I64(b)]) => I64(a.checked_rem(*b).ok_or(Code::IntegerOverflow)?),
            (Self::Negate, [I64(a)]) => I64(a.wrapping_neg()),
            (Self::Lt, [I64(a), I64(b)]) => Bool(a < b),
            (Self::Le, [I64(a), I64(b)]) => Bool(a <= b),
            (Self::Gt, [I64(a), I64(b)]) => Bool(a > b),
            (Self::Ge, [I64(a), I64(b)]) => Bool(a >= b),
            (Self::Eq, [I64(a), I64(b)]) => Bool(a == b),
            (Self::Ne, [I64(a), I64(b)]) => Bool(a != b),
            (Self::And, [Bool(a), Bool(b)]) => Bool(*a && *b),
            (Self::Or, [Bool(a), Bool(b)]) => Bool(*a || *b),
            (Self::Not, [Bool(a)]) => Bool(!a),
            (Self::Print, [I64(a)]) => {
                let digits = a.to_string();
                let extra = digits.len() + 1;
                if output
                    .len()
                    .checked_add(extra)
                    .is_none_or(|size| size > output_limit)
                {
                    return Err(Code::OutputLimit);
                }
                output
                    .try_reserve(extra)
                    .map_err(|_| Code::EngineResourceLimit)?;
                output.push_str(&digits);
                output.push(' ');
                stack.truncate(base);
                return Ok(());
            }
            _ => return Err(Code::TypeMismatch),
        };

        stack.truncate(base);
        stack.push(result);
        Ok(())
    }

    // Called only after the common arity check, so the suffix has the exact shape
    // required by the shuffle. Apply the same rearrangement to types and values.
    fn shuffle<T: Copy>(self, stack: &mut Vec<T>, base: usize) {
        match self {
            Self::Dup | Self::Over => stack.push(stack[base]),
            Self::Drop => stack.truncate(base),
            Self::Swap | Self::Rot => stack[base..].rotate_left(1),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_scalar_operations_leave_stack_and_output_unchanged() {
        let mut output = String::from("1 ");
        let mut stack = vec![Value::I64(2), Value::I64(0)];
        assert_eq!(
            Prim::Div.run(&mut stack, &mut output, 100, 2),
            Err(Code::DivisionByZero)
        );
        assert_eq!(stack, [Value::I64(2), Value::I64(0)]);

        assert_eq!(
            Prim::Over.run(&mut stack, &mut output, 100, 2),
            Err(Code::StackLimit)
        );
        assert_eq!(stack, [Value::I64(2), Value::I64(0)]);

        assert_eq!(
            Prim::Print.run(&mut stack, &mut output, 3, 2),
            Err(Code::OutputLimit)
        );
        assert_eq!(stack, [Value::I64(2), Value::I64(0)]);
        assert_eq!(output, "1 ");
    }
}
