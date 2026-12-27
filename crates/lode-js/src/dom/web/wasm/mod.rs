//! `WebAssembly`. `wasm.js` has the interfaces and reads what a page passes, in the order the
//! specification gives; the modules, and what instances are made of, are here and in `lode-wasm`.
//!
//! The interfaces hold numbers: the index of a function, table, memory or global in the
//! context's [`Store`]. Whatever a store holds stays until the context ends, as in the store of
//! any other engine without a collector of its own; only objects of WebAssembly and the values
//! of `externref`s are freed.
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
    sync::Arc,
};

use boa_engine::{
    Context, JsArgs, JsData, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue,
    NativeFunction,
    object::{
        FunctionObjectBuilder,
        builtins::{JsArray, JsArrayBuffer, JsDataView, JsTypedArray},
    },
};
use boa_gc::{Finalize, Trace};
use lode_wasm::{
    Extern, ExternType, FuncType, GlobalType, HeapType, Host, InstantiateError, Limits, Module,
    Pin, RefType, Reference, Store, TableType, Trap, ValType, host_ref, i31_ref,
};

use self::strings::{Builtin, Given, Options};
use super::{encoding, illegal, lazy};

mod strings;

pub(in crate::dom) static BINDING: lazy::Binding = lazy::Binding {
    source: include_str!("wasm.js"),
    hooks: &[
        setup,
        allowed,
        source,
        compile,
        imports,
        exports,
        sections,
        instantiate,
        wide,
        memory,
        buffer,
        grow_memory,
        table,
        table_get,
        table_set,
        grow_table,
        table_size,
        global,
        import_global,
        global_get,
        global_set,
        tag,
        exception,
        exception_values,
    ],
};

/// Bytes the memories of a context may have together.
const MAX_MEMORY: usize = 1 << 30;
/// Bytes of a module.
const MAX_MODULE: usize = 64 << 20;

/// Whether the page's CSP lets it compile modules (`'unsafe-eval'` or `'wasm-unsafe-eval'`).
struct Allowed(bool);

impl crate::JsCtx<'_> {
    /// Sets whether the page may compile WebAssembly, by its CSP.
    pub fn set_wasm_allowed(&mut self, allowed: bool) {
        self.ctx.insert_data(Allowed(allowed));
    }
}

#[derive(JsData, Finalize, Trace)]
struct Handle(#[unsafe_ignore_trace] Arc<Compiled>);

/// A module, and what it has from the engine.
#[derive(Debug)]
pub(in crate::dom) struct Compiled {
    module: Arc<Module>,
    options: Options,
}

/// The module of a handle, for a structured clone.
pub(in crate::dom) fn module_of(handle: &JsObject) -> Option<Arc<Compiled>> {
    Some(handle.downcast_ref::<Handle>()?.0.clone())
}

pub(in crate::dom) fn handle(module: Arc<Compiled>) -> JsObject {
    JsObject::from_proto_and_data(None, Handle(module))
}

/// An object of WebAssembly that script has: a struct or an array, which is this itself, or an
/// exception, which `WebAssembly.Exception` holds this for.
#[derive(JsData, Finalize, Trace)]
struct Held {
    #[unsafe_ignore_trace]
    value: u64,
    #[unsafe_ignore_trace]
    _pin: Pin,
    /// Whose store it is in.
    #[unsafe_ignore_trace]
    machine: Weak<Machine>,
}

/// A function that a module imports: one of the page, or one of the engine.
enum Import {
    Page { callee: JsObject, ty: FuncType },
    Builtin(Builtin),
}

/// The values behind references to something of the page, by number.
#[derive(Default)]
struct Externs {
    values: Vec<Option<JsValue>>,
    free: Vec<u32>,
    /// The number of values at which to look for unused ones.
    limit: usize,
}

struct Machine {
    /// Elsewhere (and an empty one here) only while a function runs, when no script does.
    store: RefCell<Store>,
    imports: RefCell<Vec<Rc<Import>>>,
    externs: RefCell<Externs>,
    /// The `buffer` of each memory that has one. It holds the memory's bytes, but while a
    /// function runs.
    buffers: RefCell<Vec<(u32, JsArrayBuffer)>>,
    /// The function objects of functions that script has seen, both ways.
    functions: RefCell<HashMap<u32, JsObject>>,
    indices: RefCell<HashMap<JsObject, u32>>,
    /// Calls that run, or whose arguments or results are being converted, which may hold `externref`s that
    /// nothing else does.
    calls: Cell<u32>,
    /// The tag of what script throws.
    js_tag: Cell<Option<u32>>,
    /// `(kind, message) => error` and `(iterable, n) => array` and `value => BigInt`.
    error: JsObject,
    list: JsObject,
    bigint: JsObject,
    /// `number => object`, the one script has for that reference if it still has one, and
    /// `(number, held, whether it is an exception) => object`, a new one.
    known: JsObject,
    keep: JsObject,
    /// `value => held`, if the value is a `WebAssembly.Exception`.
    thrown: JsObject,
}

fn machine(ctx: &Context) -> JsResult<Rc<Machine>> {
    ctx.get_data::<Rc<Machine>>().cloned().ok_or_else(illegal)
}

fn setup(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let function = |i| args.get_or_undefined(i).as_callable().ok_or_else(illegal);
    let machine = Machine {
        store: RefCell::new(Store::new(MAX_MEMORY)),
        imports: RefCell::default(),
        externs: RefCell::default(),
        buffers: RefCell::default(),
        functions: RefCell::default(),
        indices: RefCell::default(),
        calls: Cell::new(0),
        js_tag: Cell::new(None),
        error: function(0)?,
        list: function(1)?,
        bigint: function(2)?,
        known: function(3)?,
        keep: function(4)?,
        thrown: function(5)?,
    };
    ctx.insert_data(Rc::new(machine));
    Ok(JsValue::undefined())
}

impl Machine {
    /// Takes the store out to run a function, with every memory's bytes in it.
    fn enter(&self, ctx: &mut Context) -> Store {
        let mut store = self.store.replace(Store::new(0));
        for (memory, buffer) in &*self.buffers.borrow() {
            buffer.exchange(store.memory(*memory), ctx);
        }
        store
    }

    /// Puts the store back, and the bytes where script sees them. The buffer of a memory that
    /// grew is detached; the next one is made when it is asked for.
    fn leave(&self, mut store: Store, ctx: &mut Context) {
        self.buffers.borrow_mut().retain(|(memory, buffer)| {
            if store.take_grown(*memory) {
                buffer.reclaim(ctx);
                false
            } else {
                buffer.exchange(store.memory(*memory), ctx);
                true
            }
        });
        self.store.replace(store);
    }

    fn call(self: &Rc<Self>, func: u32, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
        let ty = self.store.borrow().func_type(func).clone();
        self.calls.set(self.calls.get() + 1);
        let result = self.call_typed(func, &ty, args, ctx);
        self.calls.set(self.calls.get() - 1);
        if self.calls.get() == 0 {
            self.sweep();
        }
        result
    }

    fn call_typed(
        self: &Rc<Self>,
        func: u32,
        ty: &FuncType,
        args: &[JsValue],
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        if has_secret(ty) {
            return Err(secret());
        }
        let mut values = Vec::with_capacity(ty.params.len());
        for (i, ty) in ty.params.iter().enumerate() {
            values.push(self.lower(args.get_or_undefined(i), *ty, ctx)?);
        }
        let results = self.run(func, &values, ctx)?;
        match (&*ty.results, &*results) {
            ([], _) => Ok(JsValue::undefined()),
            ([ty], [value]) => self.lift(*value, *ty, ctx),
            (types, values) => {
                let mut list = Vec::with_capacity(types.len());
                for (value, ty) in values.iter().zip(types) {
                    list.push(self.lift(*value, *ty, ctx)?);
                }
                Ok(JsArray::from_iter(list, ctx).into())
            }
        }
    }

    fn run(self: &Rc<Self>, func: u32, values: &[u64], ctx: &mut Context) -> JsResult<Vec<u64>> {
        self.calls.set(self.calls.get() + 1);
        let mut store = self.enter(ctx);
        let mut page = Page {
            machine: self.clone(),
            ctx,
            error: None,
        };
        let result = store.call(&mut page, func, values);
        let error = page.error;
        self.leave(store, ctx);
        self.calls.set(self.calls.get() - 1);
        result.map_err(|trap| match error {
            Some(error) => error,
            None => match trap {
                Trap::Exception(value) => self.uncaught(value, ctx),
                trap => self.trap(trap, ctx),
            },
        })
    }

    /// What script gets of an exception that WebAssembly did not catch: the value itself if
    /// script threw it.
    fn uncaught(self: &Rc<Self>, value: u64, ctx: &mut Context) -> JsError {
        let store = self.store.borrow();
        let from_script = store
            .exception(value)
            .filter(|(tag, _)| Some(*tag) == self.js_tag.get())
            .map(|(_, values)| values[0]);
        drop(store);
        let value = match from_script {
            Some(value) => self.lift(value, ValType::EXTERN_REF, ctx),
            None => self.object(value, true, ctx),
        };
        match value {
            Ok(value) => ctx.error_of(value),
            Err(error) => error,
        }
    }

    /// What script threw, as an exception in the store.
    fn throw(self: &Rc<Self>, error: JsError, ctx: &mut Context) -> Result<u64, JsError> {
        let value = error.into_opaque(ctx)?;
        let undefined = JsValue::undefined();
        let held = self
            .thrown
            .call(&undefined, std::slice::from_ref(&value), ctx)?;
        if let Some(value) = self.held(&held) {
            return Ok(value);
        }
        let tag = self.js_tag();
        let payload = self.lower(&value, ValType::EXTERN_REF, ctx)?;
        let made = self.store.borrow_mut().new_exception(tag, &[payload]);
        made.map_err(|trap| self.trap(trap, ctx))
    }

    fn js_tag(&self) -> u32 {
        self.js_tag.get().unwrap_or_else(|| {
            let mut store = self.store.borrow_mut();
            let ty = store.type_id(&FuncType {
                params: [ValType::EXTERN_REF].into(),
                results: Box::default(),
            });
            let tag = store.new_tag(ty);
            self.js_tag.set(Some(tag));
            tag
        })
    }

    fn hold(self: &Rc<Self>, value: u64) -> JsObject {
        let held = Held {
            value,
            _pin: self.store.borrow_mut().pin(value),
            machine: Rc::downgrade(self),
        };
        JsObject::from_proto_and_data(None, held)
    }

    /// The reference that an object of this store is for.
    fn held(self: &Rc<Self>, value: &JsValue) -> Option<u64> {
        let object = value.as_object()?;
        let held = object.downcast_ref::<Held>()?;
        std::ptr::eq(held.machine.as_ptr(), Rc::as_ptr(self)).then_some(held.value)
    }

    /// Script's object for an object or an exception.
    fn object(
        self: &Rc<Self>,
        value: u64,
        exception: bool,
        ctx: &mut Context,
    ) -> JsResult<JsValue> {
        let number = JsValue::from(value as f64);
        let undefined = JsValue::undefined();
        let known = self
            .known
            .call(&undefined, std::slice::from_ref(&number), ctx)?;
        if !known.is_undefined() {
            return Ok(known);
        }
        let held = self.hold(value).into();
        self.keep
            .call(&undefined, &[number, held, exception.into()], ctx)
    }

    fn trap(&self, trap: Trap, ctx: &mut Context) -> JsError {
        if trap == Trap::StackOverflow {
            return JsNativeError::range()
                .with_message("Maximum call stack size exceeded")
                .into();
        }
        self.fail("RuntimeError", &trap.to_string(), ctx)
    }

    /// An error of one of the classes `wasm.js` defines.
    fn fail(&self, kind: &str, message: &str, ctx: &mut Context) -> JsError {
        let args = [JsString::from(kind).into(), JsString::from(message).into()];
        match self.error.call(&JsValue::undefined(), &args, ctx) {
            Ok(error) => ctx.error_of(error),
            Err(error) => error,
        }
    }

    // ---- values ----

    /// `ToWebAssemblyValue`.
    fn lower(self: &Rc<Self>, value: &JsValue, ty: ValType, ctx: &mut Context) -> JsResult<u64> {
        Ok(match ty {
            ValType::I32 => u64::from(value.to_i32(ctx)?.cast_unsigned()),
            ValType::F32 => u64::from((value.to_number(ctx)? as f32).to_bits()),
            ValType::F64 => value.to_number(ctx)?.to_bits(),
            ValType::I64 => {
                let value = match value.as_bigint() {
                    Some(value) => value,
                    None => self
                        .bigint
                        .call(&JsValue::undefined(), std::slice::from_ref(value), ctx)?
                        .as_bigint()
                        .ok_or_else(illegal)?,
                };
                low_bits(&value.to_string_radix(10))
            }
            ValType::V128 => return Err(secret()),
            ValType::Ref(ty) => self.lower_ref(value, ty)?,
        })
    }

    fn lower_ref(self: &Rc<Self>, value: &JsValue, ty: RefType) -> JsResult<u64> {
        let refused = || {
            JsNativeError::typ().with_message(format!(
                "WebAssembly: the value is not of type {}",
                ValType::Ref(ty).name()
            ))
        };
        let store = self.store.borrow();
        let lowered = match store.family(ty.heap) {
            HeapType::Exn => return Err(secret()),
            _ if value.is_null() => 0,
            HeapType::Func => {
                let index = value
                    .object()
                    .and_then(|object| self.indices.borrow().get(object).copied());
                u64::from(index.ok_or_else(refused)?) + 1
            }
            _ => {
                if let Some(n) = value.as_number()
                    && n.trunc() == n
                    && (-1_073_741_824.0..1_073_741_824.0).contains(&n)
                    && (n != 0.0 || n.is_sign_positive())
                {
                    i31_ref(n as i32)
                } else if let Some(object) = self.held(value) {
                    object
                } else if matches!(ty.heap, HeapType::Any | HeapType::Extern) {
                    self.externs.borrow_mut().add(value.clone())
                } else {
                    return Err(refused().into());
                }
            }
        };
        if store.is(lowered, ty) {
            Ok(lowered)
        } else {
            Err(refused().into())
        }
    }

    /// `ToJSValue`.
    fn lift(self: &Rc<Self>, value: u64, ty: ValType, ctx: &mut Context) -> JsResult<JsValue> {
        Ok(match ty {
            ValType::I32 => JsValue::from((value as u32).cast_signed()),
            ValType::F32 => JsValue::from(f64::from(f32::from_bits(value as u32))),
            ValType::F64 => JsValue::from(f64::from_bits(value)),
            ValType::I64 => JsValue::from(boa_engine::JsBigInt::from(value.cast_signed())),
            ValType::V128 => return Err(secret()),
            ValType::Ref(ty) => self.lift_ref(value, ty, ctx)?,
        })
    }

    fn lift_ref(self: &Rc<Self>, value: u64, ty: RefType, ctx: &mut Context) -> JsResult<JsValue> {
        let family = self.store.borrow().family(ty.heap);
        Ok(match (family, Reference::of(value)) {
            (HeapType::Exn, _) => return Err(secret()),
            (_, Reference::Null) => JsValue::null(),
            (HeapType::Func, _) => self.function(value as u32 - 1, ctx)?.into(),
            (_, Reference::I31(n)) => n.into(),
            (_, Reference::Object) => self.object(value, false, ctx)?,
            (_, Reference::Host(id)) => self.externs.borrow().values[id as usize]
                .clone()
                .unwrap_or_default(),
        })
    }

    /// The function object of a function: the page's own for an imported one that is no export.
    fn function(self: &Rc<Self>, func: u32, ctx: &mut Context) -> JsResult<JsObject> {
        if let Some(object) = self.functions.borrow().get(&func) {
            return Ok(object.clone());
        }
        let store = self.store.borrow();
        let name = store.index_in_module(func).unwrap_or(func);
        let length = store.func_type(func).params.len();
        drop(store);
        let call = NativeFunction::from_copy_closure_with_captures(
            |_, args, func: &u32, ctx| machine(ctx)?.call(*func, args, ctx),
            func,
        );
        let object: JsObject = FunctionObjectBuilder::new(ctx.realm(), call)
            .name(JsString::from(name.to_string()))
            .length(length)
            .constructor(false)
            .build()
            .into();
        // An object is a key once the engine has seen it.
        object.is_extensible(ctx)?;
        self.functions.borrow_mut().insert(func, object.clone());
        self.indices.borrow_mut().insert(object.clone(), func);
        Ok(object)
    }

    /// Frees the values of `externref`s that nothing in the store holds, now and then.
    fn sweep(&self) {
        let mut externs = self.externs.borrow_mut();
        let used = externs.values.len() - externs.free.len();
        if used <= externs.limit.max(1024) {
            return;
        }
        let mut held = vec![false; externs.values.len()];
        for value in self.store.borrow_mut().host_refs() {
            if let Some(held) = held.get_mut(value as usize) {
                *held = true;
            }
        }
        for (i, held) in held.into_iter().enumerate() {
            if !held && externs.values[i].take().is_some() {
                externs.free.push(i as u32);
            }
        }
        externs.limit = 2 * (externs.values.len() - externs.free.len());
    }
}

impl Externs {
    fn add(&mut self, value: JsValue) -> u64 {
        let index = match self.free.pop() {
            Some(index) => {
                self.values[index as usize] = Some(value);
                index as usize
            }
            None => {
                self.values.push(Some(value));
                self.values.len() - 1
            }
        };
        host_ref(index as u32)
    }
}

/// Script has no value for a vector or a reference to an exception.
fn secret() -> JsError {
    JsNativeError::typ()
        .with_message("WebAssembly: a v128 or exnref cannot go to or from JavaScript")
        .into()
}

fn has_secret(ty: &FuncType) -> bool {
    ty.params.iter().chain(&ty.results).any(|ty| match ty {
        ValType::V128 => true,
        ValType::Ref(ty) => matches!(ty.heap, HeapType::Exn | HeapType::NoExn),
        _ => false,
    })
}

/// The low 64 bits of a decimal integer in two's complement (`ToBigInt64`).
fn low_bits(decimal: &str) -> u64 {
    let digits = decimal.trim_start_matches('-');
    let value = digits.bytes().fold(0_u64, |value, digit| {
        value
            .wrapping_mul(10)
            .wrapping_add(u64::from(digit.wrapping_sub(b'0')))
    });
    if digits.len() < decimal.len() {
        value.wrapping_neg()
    } else {
        value
    }
}

/// The page, for a running function.
struct Page<'a, 'b> {
    machine: Rc<Machine>,
    ctx: &'a mut Context<'b>,
    /// What a function of the page threw, or why the script must stop.
    error: Option<JsError>,
}

impl Page<'_, '_> {
    fn call_import(
        &mut self,
        callee: &JsObject,
        ty: &FuncType,
        values: &mut [u64],
    ) -> JsResult<()> {
        let machine = self.machine.clone();
        if has_secret(ty) {
            return Err(secret());
        }
        let (params, results) = (&ty.params, &ty.results);
        let mut args = Vec::with_capacity(params.len());
        for (value, ty) in values.iter().zip(params) {
            args.push(machine.lift(*value, *ty, self.ctx)?);
        }
        let result = callee.call(&JsValue::undefined(), &args, self.ctx)?;
        match &**results {
            [] => {}
            [ty] => values[0] = machine.lower(&result, *ty, self.ctx)?,
            types => {
                let n = JsValue::from(types.len() as u32);
                let list = machine
                    .list
                    .call(&JsValue::undefined(), &[result, n], self.ctx)?
                    .as_object()
                    .ok_or_else(illegal)?;
                for (i, ty) in types.iter().enumerate() {
                    let value = list.get(i as u32, self.ctx)?;
                    values[i] = machine.lower(&value, *ty, self.ctx)?;
                }
            }
        }
        Ok(())
    }
}

impl Host for Page<'_, '_> {
    fn call(&mut self, store: &mut Store, id: u32, values: &mut [u64]) -> Result<(), Trap> {
        let machine = self.machine.clone();
        let import = machine.imports.borrow()[id as usize].clone();
        let (callee, ty) = match &*import {
            Import::Page { callee, ty } => (callee, ty),
            Import::Builtin(builtin) => {
                let mut externs = machine.externs.borrow_mut();
                let result = builtin.call(store, &mut externs, values);
                drop(externs);
                return result.map_err(|why| {
                    let message = format!("WebAssembly js-string: {why}");
                    self.error = Some(machine.fail("RuntimeError", &message, self.ctx));
                    Trap::Host
                });
            }
        };
        machine.leave(std::mem::replace(store, Store::new(0)), self.ctx);
        let result = self.call_import(callee, ty, values);
        let result = result.map_err(|error| match machine.throw(error, self.ctx) {
            Ok(value) => Trap::Exception(value),
            // No `catch` sees this.
            Err(error) => {
                self.error = Some(error);
                Trap::Host
            }
        });
        *store = machine.enter(self.ctx);
        result
    }

    fn poll(&mut self) -> bool {
        self.error = self.ctx.poll_stop();
        self.error.is_some()
    }
}

// ---- what wasm.js calls ----

fn index(args: &[JsValue], i: usize) -> JsResult<u32> {
    let n = args.get_or_undefined(i).as_number().ok_or_else(illegal)?;
    Ok(n as u32)
}

/// A size: a number, or a `BigInt` for a memory or table with 64-bit addresses. `None` if it is
/// left out, as `undefined`.
fn size(args: &[JsValue], i: usize) -> Option<u64> {
    let value = args.get_or_undefined(i);
    match value.as_bigint() {
        Some(value) => Some(low_bits(&value.to_string_radix(10))),
        None => value.as_number().map(|n| n as u64),
    }
}

/// `minimum, maximum, wide` from argument `i` on.
fn limits(args: &[JsValue], i: usize) -> JsResult<Limits> {
    Ok(Limits {
        min: size(args, i).ok_or_else(illegal)?,
        max: size(args, i + 1),
        wide: args.get_or_undefined(i + 2).to_boolean(),
    })
}

fn type_named(args: &[JsValue], i: usize) -> JsResult<ValType> {
    let name = args.get_or_undefined(i).as_string().ok_or_else(illegal)?;
    Ok(match &*name.to_std_string_lossy() {
        "i32" => ValType::I32,
        "i64" => ValType::I64,
        "f32" => ValType::F32,
        "f64" => ValType::F64,
        "v128" => ValType::V128,
        "anyfunc" | "funcref" => ValType::FUNC_REF,
        "externref" => ValType::EXTERN_REF,
        _ => return Err(illegal()),
    })
}

fn module(args: &[JsValue]) -> JsResult<Arc<Compiled>> {
    let object = args.get_or_undefined(0).as_object().ok_or_else(illegal)?;
    let handle = object.downcast_ref::<Handle>().ok_or_else(illegal)?;
    Ok(handle.0.clone())
}

fn maybe(value: Option<u32>) -> JsValue {
    value.map_or_else(JsValue::undefined, JsValue::from)
}

/// A size of a memory or table: a `BigInt` where its addresses are `i64`s, and else a number.
fn sized(value: u64, wide: bool) -> JsValue {
    if wide {
        boa_engine::JsBigInt::from(value).into()
    } else {
        JsValue::from(value as f64)
    }
}

/// Whether a memory (or else a table) has 64-bit addresses.
fn wide(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let store = machine.store.borrow();
    let index = index(args, 1)?;
    Ok(if args.get_or_undefined(0).to_boolean() {
        store.is_wide(index)
    } else {
        store.table_type(index).limits.wide
    }
    .into())
}

fn allowed(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    Ok(ctx.get_data::<Allowed>().is_none_or(|a| a.0).into())
}

/// Whether a value is a buffer or a view of one, or a copy of its bytes.
fn source(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let value = args.get_or_undefined(0);
    if !args.get_or_undefined(1).to_boolean() {
        let object = value.as_object();
        return Ok(object
            .is_some_and(|o| {
                JsArrayBuffer::from_object(o.clone()).is_ok()
                    || JsTypedArray::from_object(o.clone()).is_ok()
                    || JsDataView::from_object(o).is_ok()
            })
            .into());
    }
    match encoding::bytes_up_to(value, MAX_MODULE, ctx)? {
        Some(bytes) => Ok(JsArrayBuffer::from_bytes(&bytes, ctx)?.into()),
        None => Err(super::limit()),
    }
}

/// A module of the bytes, or a string that says what is wrong with them; for `(bytes, whether it
/// has the functions for strings, the name of the module of strings)`.
fn compile(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let constants = args.get_or_undefined(2).as_string();
    let options = Options {
        functions: args.get_or_undefined(1).to_boolean(),
        constants: constants.map(|name| name.to_std_string_lossy().into()),
    };
    let bytes = encoding::bytes_up_to(args.get_or_undefined(0), MAX_MODULE, ctx)?;
    let Some(bytes) = bytes else {
        return Ok(JsString::from("the module is too large").into());
    };
    Ok(match Module::new(&bytes) {
        Ok(module) => {
            let mut imports = module.imports().iter();
            match imports.try_for_each(|import| options.given(&module, import).map(|_| ())) {
                Ok(()) => handle(Arc::new(Compiled {
                    module: Arc::new(module),
                    options,
                }))
                .into(),
                Err(error) => JsString::from(error).into(),
            }
        }
        Err(error) => JsString::from(error.to_string()).into(),
    })
}

/// `[module, name, kind, index, …]` of what the page must give, and for a global whether it is
/// mutable and its type after that.
fn imports(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut out: Vec<JsValue> = Vec::new();
    let compiled = module(args)?;
    for (i, import) in compiled.module.imports().iter().enumerate() {
        if !matches!(compiled.options.given(&compiled.module, import), Ok(None)) {
            continue;
        }
        out.push(JsString::from(&*import.module).into());
        out.push(JsString::from(&*import.name).into());
        out.push(JsString::from(import.ty.kind()).into());
        out.push(JsValue::from(i as u32));
        match import.ty {
            ExternType::Global(ty) => {
                out.push(ty.mutable.into());
                out.push(JsString::from(ty.value.name()).into());
            }
            _ => out.extend([JsValue::undefined(), JsValue::undefined()]),
        }
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

/// `[name, kind, …]`.
fn exports(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut out: Vec<JsValue> = Vec::new();
    for export in module(args)?.module.exports() {
        out.push(JsString::from(&*export.name).into());
        out.push(JsString::from(export.ty.kind()).into());
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

fn sections(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let name = args.get_or_undefined(1).as_string().ok_or_else(illegal)?;
    // A section's name is Unicode, so half a pair is in none.
    let name = name.to_std_string().ok();
    let module = &module(args)?.module;
    let mut out: Vec<JsValue> = Vec::new();
    let found = name.as_deref().map(|name| module.custom_sections(name));
    for section in found.into_iter().flatten() {
        out.push(JsArrayBuffer::from_bytes(section, ctx)?.into());
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

/// Instantiates a module with an array of what it imports from the page: functions, and the numbers of
/// tables, memories, globals and tags. Gives an array of what it exports in the same form.
fn instantiate(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let compiled = module(args)?;
    let module = &compiled.module;
    let given = args.get_or_undefined(1).as_object().ok_or_else(illegal)?;
    let types = machine.store.borrow_mut().types_of(module);
    let mut linked = Vec::with_capacity(module.imports().len());
    let mut next = 0;
    for import in module.imports() {
        match compiled.options.given(module, import) {
            Ok(Some(Given::Function(builtin))) => {
                let ExternType::Func(ty) = import.ty else {
                    return Err(illegal());
                };
                let mut imports = machine.imports.borrow_mut();
                let id = imports.len() as u32;
                imports.push(Rc::new(Import::Builtin(builtin)));
                let func = machine.store.borrow_mut().host_func(types[ty as usize], id);
                linked.push(Extern::Func(func));
                continue;
            }
            Ok(Some(Given::String(text))) => {
                let ExternType::Global(ty) = import.ty else {
                    return Err(illegal());
                };
                let value = machine.externs.borrow_mut().add(text.into());
                let global = machine.store.borrow_mut().new_global(ty, value.into());
                linked.push(Extern::Global(global));
                continue;
            }
            _ => {}
        }
        let value = given.get(next, ctx)?;
        next += 1;
        linked.push(match import.ty {
            ExternType::Func(ty) => {
                let callee = value.as_callable().ok_or_else(illegal)?;
                let known = machine.indices.borrow().get(&callee).copied();
                Extern::Func(known.unwrap_or_else(|| {
                    let ty = types[ty as usize];
                    let mut imports = machine.imports.borrow_mut();
                    let mut store = machine.store.borrow_mut();
                    let func = store.host_func(ty, imports.len() as u32);
                    let ty = store.type_at(ty).clone();
                    imports.push(Rc::new(Import::Page { callee, ty }));
                    func
                }))
            }
            ExternType::Table(_) => Extern::Table(index(&[value], 0)?),
            ExternType::Memory(_) => Extern::Memory(index(&[value], 0)?),
            ExternType::Global(_) => Extern::Global(index(&[value], 0)?),
            ExternType::Tag(_) => Extern::Tag(index(&[value], 0)?),
        });
    }
    // Segments are written now, so the memories must have their bytes.
    let mut store = machine.enter(ctx);
    let made = store.instantiate(module, &linked);
    machine.leave(store, ctx);
    let instance = made.map_err(|error| match error {
        InstantiateError::Trap(trap) => machine.trap(trap, ctx),
        InstantiateError::Link(message) => machine.fail("LinkError", &message, ctx),
        InstantiateError::Limit => JsNativeError::range()
            .with_message("WebAssembly.Instance(): could not allocate memory")
            .into(),
    })?;
    let start = machine.store.borrow().start(instance);
    if let Some(start) = start {
        machine.run(start, &[], ctx)?;
    }
    let mut out: Vec<JsValue> = Vec::with_capacity(module.exports().len());
    for i in 0..module.exports().len() {
        let export = machine.store.borrow().export(instance, i);
        out.push(match export {
            Extern::Func(func) => machine.function(func, ctx)?.into(),
            Extern::Table(i) | Extern::Memory(i) | Extern::Global(i) | Extern::Tag(i) => i.into(),
        });
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

fn memory(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let limits = limits(args, 0)?;
    Ok(maybe(machine(ctx)?.store.borrow_mut().new_memory(limits)))
}

fn buffer(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, memory) = (machine(ctx)?, index(args, 0)?);
    let mut buffers = machine.buffers.borrow_mut();
    if let Some((_, buffer)) = buffers.iter().find(|(m, _)| *m == memory) {
        return Ok(buffer.clone().into());
    }
    let mut store = machine.store.borrow_mut();
    store.take_grown(memory);
    let bytes = std::mem::take(store.memory(memory));
    let buffer = JsArrayBuffer::held(bytes, ctx)?;
    buffers.push((memory, buffer.clone()));
    Ok(buffer.into())
}

fn grow_memory(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let mut store = machine.enter(ctx);
    let grown = store.grow_memory(index(args, 0)?, size(args, 1).ok_or_else(illegal)?);
    let wide = store.is_wide(index(args, 0)?);
    machine.leave(store, ctx);
    Ok(grown.map_or_else(JsValue::undefined, |n| sized(n, wide)))
}

/// A table, for `(type, value, minimum, maximum, wide)`.
fn table(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let ty = TableType {
        element: type_named(args, 0)?,
        limits: limits(args, 2)?,
    };
    let value = machine.lower(args.get_or_undefined(1), ty.element, ctx)?;
    Ok(maybe(machine.store.borrow_mut().new_table(ty, value)))
}

/// The element, or `undefined` past the end; `externref` elements may be that too, so it comes in
/// an array.
fn table_get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, table) = (machine(ctx)?, index(args, 0)?);
    let (ty, value) = {
        let mut store = machine.store.borrow_mut();
        let i = usize::try_from(size(args, 1).ok_or_else(illegal)?).ok();
        let value = i.and_then(|i| store.table(table).get(i).copied());
        (store.table_type(table), value)
    };
    let Some(value) = value else {
        return Ok(JsValue::undefined());
    };
    let value = machine.lift(value, ty.element, ctx)?;
    Ok(JsArray::from_iter([value], ctx).into())
}

/// Whether there is such an element.
fn table_set(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, table) = (machine(ctx)?, index(args, 0)?);
    let ty = machine.store.borrow().table_type(table);
    let value = machine.lower(args.get_or_undefined(2), ty.element, ctx)?;
    let mut store = machine.store.borrow_mut();
    let i = usize::try_from(size(args, 1).ok_or_else(illegal)?).ok();
    let slot = i.and_then(|i| store.table(table).get_mut(i));
    Ok(slot.map(|slot| *slot = value).is_some().into())
}

fn grow_table(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, table) = (machine(ctx)?, index(args, 0)?);
    let ty = machine.store.borrow().table_type(table);
    let value = machine.lower(args.get_or_undefined(2), ty.element, ctx)?;
    let mut store = machine.store.borrow_mut();
    let n = size(args, 1).ok_or_else(illegal)?;
    let grown = store.grow_table(table, n, value);
    Ok(grown.map_or_else(JsValue::undefined, |n| sized(n, ty.limits.wide)))
}

fn table_size(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let store = &machine(ctx)?.store;
    let limits = store.borrow().table_type(index(args, 0)?).limits;
    Ok(sized(limits.min, limits.wide))
}

/// A global, for `(type, mutable, value)`.
fn global(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let ty = GlobalType {
        value: type_named(args, 0)?,
        mutable: args.get_or_undefined(1).to_boolean(),
    };
    // `wasm.js` has seen that no value is given for a vector.
    let value = match ty.value {
        ValType::V128 => 0,
        _ => machine.lower(args.get_or_undefined(2), ty.value, ctx)?,
    };
    let global = machine.store.borrow_mut().new_global(ty, value.into());
    Ok(global.into())
}

/// A global for the module's import `i`, which cannot change and has the value.
fn import_global(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, compiled) = (machine(ctx)?, module(args)?);
    let module = &compiled.module;
    let ExternType::Global(ty) = module.imports()[index(args, 1)? as usize].ty else {
        return Err(illegal());
    };
    let types = machine.store.borrow_mut().types_of(module);
    let ty = GlobalType {
        value: ty.value.resolve(&types),
        ..ty
    };
    let value = machine.lower(args.get_or_undefined(2), ty.value, ctx)?;
    let global = machine.store.borrow_mut().new_global(ty, value.into());
    Ok(global.into())
}

/// A tag, for an array of the types of the values its exceptions hold and its length, or else the one of what script throws.
fn tag(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let Some(types) = args.get_or_undefined(0).as_object() else {
        return Ok(machine.js_tag().into());
    };
    let mut params = Vec::new();
    for i in 0..index(args, 1)? {
        params.push(type_named(&[types.get(i, ctx)?], 0)?);
    }
    let ty = FuncType {
        params: params.into(),
        results: Box::default(),
    };
    let mut store = machine.store.borrow_mut();
    let ty = store.type_id(&ty);
    Ok(store.new_tag(ty).into())
}

/// `[number, held]` of a new exception, for a tag and an array of values; `undefined` if they are
/// not as many as the tag has.
fn exception(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, tag) = (machine(ctx)?, index(args, 0)?);
    let given = args.get_or_undefined(1).as_object().ok_or_else(illegal)?;
    let ty = machine.store.borrow().tag_type(tag).clone();
    if index(args, 2)? as usize != ty.params.len() {
        return Ok(JsValue::undefined());
    }
    if has_secret(&ty) {
        return Err(secret());
    }
    let mut values = Vec::with_capacity(ty.params.len());
    for (i, ty) in ty.params.iter().enumerate() {
        let value = given.get(i as u32, ctx)?;
        values.push(machine.lower(&value, *ty, ctx)?);
    }
    let made = machine.store.borrow_mut().new_exception(tag, &values);
    let value = made.map_err(|trap| machine.trap(trap, ctx))?;
    let held = machine.hold(value).into();
    Ok(JsArray::from_iter([JsValue::from(value as f64), held], ctx).into())
}

/// The values of an exception, or `undefined` if it is of another tag.
fn exception_values(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let value = machine.held(args.get_or_undefined(0)).ok_or_else(illegal)?;
    let store = machine.store.borrow();
    let (tag, values) = store.exception(value).ok_or_else(illegal)?;
    if tag != index(args, 1)? {
        return Ok(JsValue::undefined());
    }
    let (ty, values) = (store.tag_type(tag).clone(), values.to_vec());
    drop(store);
    if has_secret(&ty) {
        return Err(secret());
    }
    let mut out = Vec::with_capacity(values.len());
    for (value, ty) in values.into_iter().zip(&ty.params) {
        out.push(machine.lift(value, *ty, ctx)?);
    }
    Ok(JsArray::from_iter(out, ctx).into())
}

fn global_get(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let machine = machine(ctx)?;
    let global = *machine.store.borrow_mut().global(index(args, 0)?);
    machine.lift(global.value, global.ty.value, ctx)
}

/// False for a global that cannot change.
fn global_set(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let (machine, index) = (machine(ctx)?, index(args, 0)?);
    let ty = machine.store.borrow_mut().global(index).ty;
    if !ty.mutable {
        return Ok(false.into());
    }
    let value = machine.lower(args.get_or_undefined(1), ty.value, ctx)?;
    machine.store.borrow_mut().global(index).value = value;
    Ok(true.into())
}

#[cfg(test)]
mod tests {
    use super::low_bits;

    #[test]
    fn a_bigint_keeps_its_low_64_bits() {
        assert_eq!(low_bits("0"), 0);
        assert_eq!(low_bits("-1"), u64::MAX);
        assert_eq!(low_bits("18446744073709551616"), 0);
        assert_eq!(low_bits("18446744073709551621"), 5);
        assert_eq!(low_bits("-9223372036854775808"), 1 << 63);
        assert_eq!(low_bits("-18446744073709551617"), u64::MAX);
    }
}
