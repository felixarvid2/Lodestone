//! The specification's tests: WebAssembly 2.0 and 3.0, and the proposals 3.0 is made of.
use std::{collections::HashMap, sync::Arc};

use lode_wasm::{
    Extern, ExternType, FuncType, GlobalType, Host, InstantiateError, Limits, Module, Reference,
    Store, TableType, Trap, ValType, host_ref,
};
use wasm_testsuite::data::{self, Proposal, SpecVersion, TestFile};
use wasm_testsuite::wast::{
    self, QuoteWat, Wast, WastArg, WastDirective, WastExecute, WastInvoke, WastRet,
    core::{NanPattern, V128Pattern, WastArgCore, WastRetCore},
    lexer::Lexer,
    parser::{self, ParseBuffer},
    token::{F32, F64},
};

/// The functions of the `spectest` module print, so they do nothing here.
struct Quiet;

impl Host for Quiet {
    fn call(&mut self, _: &mut Store, _: u32, _: &mut [u64]) -> Result<(), Trap> {
        Ok(())
    }
}

struct Runner {
    store: Store,
    /// The exports of the instances by the names they are registered under.
    registered: HashMap<String, HashMap<String, Extern>>,
    named: HashMap<String, HashMap<String, Extern>>,
    current: HashMap<String, Extern>,
    definitions: HashMap<String, Arc<Module>>,
    last_definition: Option<Arc<Module>>,
}

enum Failure {
    Module(String),
    Instantiate(InstantiateError),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Module(e) => write!(f, "module: {e}"),
            Self::Instantiate(e) => write!(f, "instance: {e}"),
        }
    }
}

fn spectest(store: &mut Store) -> HashMap<String, Extern> {
    use ValType::{F32, F64, I32, I64};
    let mut out = HashMap::new();
    for (name, params) in [
        ("print", &[][..]),
        ("print_i32", &[I32]),
        ("print_i64", &[I64]),
        ("print_f32", &[F32]),
        ("print_f64", &[F64]),
        ("print_i32_f32", &[I32, F32]),
        ("print_f64_f64", &[F64, F64]),
    ] {
        let ty = FuncType {
            params: params.into(),
            results: Box::default(),
        };
        let ty = store.type_id(&ty);
        out.insert(name.into(), Extern::Func(store.host_func(ty, 0)));
    }
    for (name, value, bits) in [
        ("global_i32", I32, 666),
        ("global_i64", I64, 666),
        ("global_f32", F32, u64::from(666.6_f32.to_bits())),
        ("global_f64", F64, 666.6_f64.to_bits()),
    ] {
        let ty = GlobalType {
            value,
            mutable: false,
        };
        out.insert(
            name.into(),
            Extern::Global(store.new_global(ty, u128::from(bits))),
        );
    }
    let limits = |min, max| Limits {
        min,
        max: Some(max),
        wide: false,
    };
    let table = TableType {
        element: ValType::FUNC_REF,
        limits: limits(10, 20),
    };
    let table = store.new_table(table, 0).unwrap();
    out.insert("table".into(), Extern::Table(table));
    let table = TableType {
        element: ValType::FUNC_REF,
        limits: Limits {
            min: 10,
            max: Some(20),
            wide: true,
        },
    };
    let table = store.new_table(table, 0).unwrap();
    out.insert("table64".into(), Extern::Table(table));
    let memory = store.new_memory(limits(1, 2)).unwrap();
    out.insert("memory".into(), Extern::Memory(memory));
    out
}

impl Runner {
    fn new() -> Self {
        let mut store = Store::new(6 << 30);
        let registered = HashMap::from([("spectest".into(), spectest(&mut store))]);
        Self {
            store,
            registered,
            named: HashMap::new(),
            current: HashMap::new(),
            definitions: HashMap::new(),
            last_definition: None,
        }
    }

    fn module(wat: &mut QuoteWat<'_>) -> Result<Arc<Module>, Failure> {
        let bytes = wat.encode().map_err(|e| Failure::Module(e.to_string()))?;
        Module::new(&bytes)
            .map(Arc::new)
            .map_err(|e| Failure::Module(e.to_string()))
    }

    fn instantiate(&mut self, module: &Arc<Module>) -> Result<HashMap<String, Extern>, Failure> {
        let imports: Vec<_> = module
            .imports()
            .iter()
            .map_while(|i| self.registered.get(&*i.module)?.get(&*i.name).copied())
            .collect();
        let instance = self
            .store
            .instantiate(module, &imports)
            .map_err(Failure::Instantiate)?;
        if let Some(start) = self.store.start(instance) {
            self.store
                .call(&mut Quiet, start, &[])
                .map_err(|t| Failure::Instantiate(InstantiateError::Trap(t)))?;
        }
        let exports = module.exports().iter().enumerate();
        Ok(exports
            .map(|(i, e)| {
                let export = self.store.export(instance, i);
                let same = matches!(
                    (&e.ty, export),
                    (ExternType::Func(_), Extern::Func(_))
                        | (ExternType::Table(_), Extern::Table(_))
                        | (ExternType::Memory(_), Extern::Memory(_))
                        | (ExternType::Global(_), Extern::Global(_))
                        | (ExternType::Tag(_), Extern::Tag(_))
                );
                assert!(same);
                (e.name.to_string(), export)
            })
            .collect())
    }

    fn export(&self, module: Option<wast::token::Id<'_>>, name: &str) -> Option<Extern> {
        let exports = match module {
            Some(id) => self.named.get(id.name())?,
            None => &self.current,
        };
        exports.get(name).copied()
    }

    fn invoke(&mut self, invoke: &WastInvoke<'_>) -> Result<Vec<u64>, Trap> {
        // A module before it was not accepted, which is a failure already.
        let Some(Extern::Func(func)) = self.export(invoke.module, invoke.name) else {
            return Err(Trap::Host);
        };
        let args: Vec<_> = invoke.args.iter().flat_map(argument).collect();
        self.store.call(&mut Quiet, func, &args)
    }

    fn execute(&mut self, exec: WastExecute<'_>) -> Result<Vec<u64>, String> {
        match exec {
            WastExecute::Invoke(invoke) => self.invoke(&invoke).map_err(|t| t.to_string()),
            WastExecute::Wat(wat) => {
                let module = Self::module(&mut QuoteWat::Wat(wat)).map_err(|e| e.to_string())?;
                match self.instantiate(&module) {
                    Ok(_) => Ok(Vec::new()),
                    Err(Failure::Instantiate(e)) => Err(e.to_string()),
                    Err(e) => Err(e.to_string()),
                }
            }
            WastExecute::Get { module, global, .. } => match self.export(module, global) {
                Some(Extern::Global(g)) => {
                    let global = *self.store.global(g);
                    let mut value = vec![global.value];
                    if global.ty.value == ValType::V128 {
                        value.push(global.high);
                    }
                    Ok(value)
                }
                _ => Err("no global".into()),
            },
        }
    }

    fn directive(&mut self, directive: WastDirective<'_>) -> Result<(), String> {
        match directive {
            WastDirective::Module(mut wat) => {
                let name = wat.name().map(|id| id.name().to_owned());
                let module = Self::module(&mut wat).map_err(|e| e.to_string())?;
                self.current = self.instantiate(&module).map_err(|e| e.to_string())?;
                if let Some(name) = name {
                    self.named.insert(name, self.current.clone());
                }
            }
            WastDirective::ModuleDefinition(mut wat) => {
                let name = wat.name().map(|id| id.name().to_owned());
                let module = Self::module(&mut wat).map_err(|e| e.to_string())?;
                if let Some(name) = name {
                    self.definitions.insert(name, module.clone());
                }
                self.last_definition = Some(module);
            }
            WastDirective::ModuleInstance {
                instance, module, ..
            } => {
                let module = match module {
                    Some(id) => {
                        let known = self.definitions.get(id.name());
                        known.cloned().ok_or("no definition")?
                    }
                    None => self.last_definition.clone().ok_or("no definition")?,
                };
                self.current = self.instantiate(&module).map_err(|e| e.to_string())?;
                if let Some(id) = instance {
                    self.named.insert(id.name().into(), self.current.clone());
                }
            }
            WastDirective::AssertMalformed {
                mut module,
                message,
                ..
            }
            | WastDirective::AssertInvalid {
                mut module,
                message,
                ..
            } => match Self::module(&mut module) {
                Err(Failure::Module(_)) => {}
                _ => return Err(format!("accepted, but: {message}")),
            },
            WastDirective::Register { name, module, .. } => {
                let exports = match module {
                    Some(id) => self.named.get(id.name()).ok_or("no module")?,
                    None => &self.current,
                };
                self.registered.insert(name.into(), exports.clone());
            }
            WastDirective::Invoke(invoke) => {
                self.invoke(&invoke).map_err(|t| t.to_string())?;
            }
            WastDirective::AssertTrap { exec, message, .. } => match self.execute(exec) {
                Ok(_) => return Err(format!("no trap, but: {message}")),
                Err(e) if e.starts_with(message) || message.starts_with(&e) => {}
                Err(e) => return Err(format!("trapped with {e}, not {message}")),
            },
            WastDirective::AssertReturn { exec, results, .. } => {
                let got = self.execute(exec)?;
                if !all_are(&got, &results) {
                    return Err(format!("got {got:x?}, not {results:x?}"));
                }
            }
            WastDirective::AssertExhaustion { call, .. } => match self.invoke(&call) {
                Err(Trap::StackOverflow) => {}
                other => return Err(format!("not exhausted: {other:?}")),
            },
            WastDirective::AssertException { exec, .. } => match self.execute(exec) {
                Err(e) if e == "uncaught exception" => {}
                other => return Err(format!("no exception: {other:?}")),
            },
            WastDirective::AssertUnlinkable {
                module, message, ..
            } => {
                let module = Self::module(&mut QuoteWat::Wat(module)).map_err(|e| e.to_string())?;
                match self.instantiate(&module) {
                    Err(Failure::Instantiate(InstantiateError::Link(_))) => {}
                    _ => return Err(format!("linked, but: {message}")),
                }
            }
            _ => return Err("directive not known".into()),
        }
        Ok(())
    }
}

fn argument(arg: &WastArg<'_>) -> Vec<u64> {
    let WastArg::Core(arg) = arg else {
        panic!("{arg:?}");
    };
    vec![match arg {
        WastArgCore::V128(v) => {
            let v = u128::from_le_bytes(v.to_le_bytes());
            return vec![v as u64, (v >> 64) as u64];
        }
        WastArgCore::I32(v) => u64::from(v.cast_unsigned()),
        WastArgCore::I64(v) => v.cast_unsigned(),
        WastArgCore::F32(v) => u64::from(v.bits),
        WastArgCore::F64(v) => v.bits,
        WastArgCore::RefNull(_) => 0,
        WastArgCore::RefExtern(v) | WastArgCore::RefHost(v) => host_ref(*v),
    }]
}

/// Whether the values, with two for a vector, are those that are wanted.
fn all_are(mut got: &[u64], wanted: &[WastRet<'_>]) -> bool {
    wanted.iter().all(|wanted| {
        let WastRet::Core(wanted) = wanted else {
            return false;
        };
        let any = match wanted {
            WastRetCore::Either(any) => &any[..],
            one => std::slice::from_ref(one),
        };
        let n = if matches!(any[0], WastRetCore::V128(_)) {
            2
        } else {
            1
        };
        let Some((value, rest)) = got.split_at_checked(n) else {
            return false;
        };
        got = rest;
        any.iter().any(|wanted| match (wanted, value) {
            (WastRetCore::V128(pattern), [low, high]) => {
                is_vector(u128::from(*low) | u128::from(*high) << 64, pattern)
            }
            (wanted, [value]) => is(*value, wanted),
            _ => false,
        })
    }) && got.is_empty()
}

fn is_vector(got: u128, wanted: &V128Pattern) -> bool {
    let lane = |i: usize, bits: usize| (got >> (i * bits)) as u64 & (u64::MAX >> (64 - bits));
    let all = |bits: usize, wanted: Vec<u64>| {
        let mask = u64::MAX >> (64 - bits);
        wanted
            .iter()
            .enumerate()
            .all(|(i, w)| lane(i, bits) == *w & mask)
    };
    match wanted {
        V128Pattern::I8x16(v) => all(8, v.iter().map(|v| *v as u64).collect()),
        V128Pattern::I16x8(v) => all(16, v.iter().map(|v| *v as u64).collect()),
        V128Pattern::I32x4(v) => all(32, v.iter().map(|v| *v as u64).collect()),
        V128Pattern::I64x2(v) => all(64, v.iter().map(|v| *v as u64).collect()),
        V128Pattern::F32x4(v) => v.iter().enumerate().all(|(i, v)| is_f32(lane(i, 32), v)),
        V128Pattern::F64x2(v) => v.iter().enumerate().all(|(i, v)| is_f64(lane(i, 64), v)),
    }
}

fn is_f32(got: u64, wanted: &NanPattern<F32>) -> bool {
    match wanted {
        NanPattern::CanonicalNan => got & 0x7fff_ffff == 0x7fc0_0000,
        NanPattern::ArithmeticNan => got & 0x7fc0_0000 == 0x7fc0_0000,
        NanPattern::Value(v) => got == u64::from(v.bits),
    }
}

fn is_f64(got: u64, wanted: &NanPattern<F64>) -> bool {
    match wanted {
        NanPattern::CanonicalNan => got & (u64::MAX >> 1) == 0x7ff8_0000_0000_0000,
        NanPattern::ArithmeticNan => got & 0x7ff8_0000_0000_0000 == 0x7ff8_0000_0000_0000,
        NanPattern::Value(v) => got == v.bits,
    }
}

fn is(got: u64, wanted: &WastRetCore<'_>) -> bool {
    match wanted {
        WastRetCore::I32(v) => got == u64::from(v.cast_unsigned()),
        WastRetCore::I64(v) => got == v.cast_unsigned(),
        WastRetCore::F32(v) => is_f32(got, v),
        WastRetCore::F64(v) => is_f64(got, v),
        WastRetCore::RefNull(_) => got == 0,
        WastRetCore::RefExtern(v) => v.is_none_or(|v| got == host_ref(v)),
        WastRetCore::RefHost(v) => got == host_ref(*v),
        WastRetCore::RefFunc(_) | WastRetCore::RefAny => got != 0,
        WastRetCore::RefI31 => matches!(Reference::of(got), Reference::I31(_)),
        WastRetCore::RefEq => {
            matches!(Reference::of(got), Reference::I31(_) | Reference::Object)
        }
        WastRetCore::RefStruct | WastRetCore::RefArray => Reference::of(got) == Reference::Object,
        _ => false,
    }
}

/// Runs a file and gives how many directives passed, and what failed.
fn run(file: &TestFile<'_>) -> (usize, Vec<String>) {
    let source = file.raw();
    let mut lexer = Lexer::new(source);
    lexer.allow_confusing_unicode(true);
    let buffer = ParseBuffer::new_with_lexer(lexer).unwrap();
    let wast: Wast<'_> = parser::parse(&buffer).unwrap();
    let mut runner = Runner::new();
    let mut passed = 0;
    let mut failed = Vec::new();
    for directive in wast.directives {
        let (line, _) = directive.span().linecol_in(source);
        match runner.directive(directive) {
            Ok(()) => passed += 1,
            Err(e) => failed.push(format!("{}:{}: {e}", file.name(), line + 1)),
        }
    }
    (passed, failed)
}

/// Runs the files on several threads, and gives what `run` does for all of them.
fn run_all(files: Vec<TestFile<'static>>) -> (usize, Vec<String>) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut all = (0, Vec::new());
        while let Some(file) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let (passed, failed) = run(file);
            all.0 += passed;
            all.1.extend(failed);
        }
        all
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4).map(|_| scope.spawn(work)).collect();
        threads.into_iter().fold((0, Vec::new()), |mut all, t| {
            let (passed, failed) = t.join().unwrap();
            all.0 += passed;
            all.1.extend(failed);
            all
        })
    })
}

/// What version 3 made right: several memories, and longer encodings of their numbers.
const CHANGED: [&str; 3] = [
    "accepted, but: multiple memories",
    "accepted, but: zero byte expected",
    "accepted, but: integer representation too long",
];

fn check(files: Vec<TestFile<'static>>, at_least: usize) {
    let (passed, mut failed) = run_all(files);
    failed.retain(|f| !CHANGED.iter().any(|c| f.ends_with(c)));
    failed.sort();
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert!(passed >= at_least, "{passed}");
}

#[test]
fn version_two() {
    check(data::spec(SpecVersion::V2).collect(), 27_000);
}

#[test]
fn version_three() {
    check(data::spec(SpecVersion::V3).collect(), 21_000);
}

#[test]
fn proposals() {
    for proposal in [
        Proposal::ExtendedConst,
        Proposal::Simd,
        Proposal::RelaxedSimd,
        Proposal::TailCall,
        Proposal::MultiMemory,
        Proposal::Memory64,
        Proposal::GC,
        Proposal::ExceptionHandling,
        Proposal::FunctionReferences,
    ] {
        check(data::proposal(proposal).collect(), 45);
    }
}
