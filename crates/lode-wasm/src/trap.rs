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
    /// There is no memory for an object.
    OutOfMemory,
    ArrayOutOfBounds,
    NullReference,
    NullFunction,
    NullStruct,
    NullArray,
    NullI31,
    NullException,
    CastFailure,
    /// An exception that nothing has caught yet, by its reference. A function of the host fails
    /// with it to throw what [`Store::new_exception`](crate::Store::new_exception) made.
    Exception(u64),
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
            Self::OutOfMemory => "allocation size too large",
            Self::ArrayOutOfBounds => "out of bounds array access",
            Self::NullReference => "null reference",
            Self::NullFunction => "null function reference",
            Self::NullStruct => "null structure reference",
            Self::NullArray => "null array reference",
            Self::NullI31 => "null i31 reference",
            Self::NullException => "null exception reference",
            Self::CastFailure => "cast failure",
            Self::Exception(_) => "uncaught exception",
        })
    }
}

impl std::error::Error for Trap {}
