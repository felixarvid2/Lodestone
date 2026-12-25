use std::fmt;

/// Why a function stopped without returning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    Unreachable,
    DivideByZero,
    IntegerOverflow,
    InvalidConversion,
    MemoryOutOfBounds,
    TableOutOfBounds,
    /// A `call_indirect` past the end of its table.
    UndefinedElement,
    /// A `call_indirect` of a null reference.
    UninitializedElement,
    SignatureMismatch,
    StackOverflow,
    /// [`Host::poll`](crate::Host::poll) asked for it.
    Interrupted,
    /// A function of the host failed; the host knows why.
    Host,
    /// The function is too large for this engine.
    TooLarge,
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreachable => "unreachable",
            Self::DivideByZero => "integer divide by zero",
            Self::IntegerOverflow => "integer overflow",
            Self::InvalidConversion => "invalid conversion to integer",
            Self::MemoryOutOfBounds => "out of bounds memory access",
            Self::TableOutOfBounds => "out of bounds table access",
            Self::UndefinedElement => "undefined element",
            Self::UninitializedElement => "uninitialized element",
            Self::SignatureMismatch => "indirect call type mismatch",
            Self::StackOverflow => "call stack exhausted",
            Self::Interrupted => "interrupted",
            Self::Host => "host function failed",
            Self::TooLarge => "function too large",
        })
    }
}

impl std::error::Error for Trap {}
