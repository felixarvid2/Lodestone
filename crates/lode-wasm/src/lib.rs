//! WebAssembly in safe Rust: `wasmparser` decodes and validates, `translate` turns each function
//! into code for registers when it is first called, and `run` interprets that.
//!
//! A [`Store`] owns everything instances are made of, and keeps it until it is dropped. What the
//! embedder adds is a [`Host`]: the functions a module imports, and when to stop.
//!
//! A value outside is the 64 bits of a register: an `i32` or `f32` in the low half with zeros
//! above, a `v128` in two registers with the low half first, a reference to a function as its index
//! plus one, and any other as [`Reference::of`] reads it; zero is the null reference.
mod code;
mod heap;
mod module;
mod run;
mod simd;
mod store;
mod translate;
mod trap;
mod types;

pub use heap::{Pin, Reference, host_ref, i31_ref};
pub use module::{Error, Export, ExternType, GlobalType, Import, Limits, Module, TableType};
pub use store::{Extern, Global, Host, InstantiateError, PAGE, Store};
pub use trap::Trap;
pub use types::{FuncType, HeapType, RefType, ValType};
