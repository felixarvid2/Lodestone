//! WebAssembly in safe Rust: `wasmparser` decodes and validates, `translate` turns each function
//! into code for registers when it is first called, and `run` interprets that.
//!
//! A [`Store`] owns everything instances are made of, and keeps it until it is dropped. What the
//! embedder adds is a [`Host`]: the functions a module imports, and when to stop.
//!
//! A value outside is the 64 bits of a register: an `i32` or `f32` in the low half with zeros
//! above, a `v128` in two registers with the low half first, a `funcref` as the index of the function plus one, an `externref` as whatever number
//! the host chose; zero is the null reference.
mod code;
mod module;
mod run;
mod simd;
mod store;
mod translate;
mod trap;

pub use module::{
    Error, Export, ExternType, FuncType, GlobalType, Import, Limits, Module, TableType, ValType,
};
pub use store::{Extern, Global, Host, InstantiateError, PAGE, Store};
pub use trap::Trap;
