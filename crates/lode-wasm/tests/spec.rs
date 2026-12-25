//! The specification's tests: WebAssembly 2.0 without vectors, and the proposals after it that
//! this engine has.
use std::{collections::HashMap, sync::Arc};

use lode_wasm::{
    Extern, ExternType, FuncType, GlobalType, Host, InstantiateError, Limits, Module, Store,
    TableType, Trap, ValType,
};
use wasm_testsuite::data::{self, Proposal, SpecVersion, TestFile};
use wasm_testsuite::wast::{
    self, QuoteWat, Wast, WastArg, WastDirective, WastExecute, WastInvoke, WastRet,
    core::{NanPattern, WastArgCore, WastRetCore},
    lexer::Lexer,
    parser::{self, ParseBuffer},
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
        out.insert(name.into(), Extern::Func(store.host_func(&ty, 0)));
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
        out.insert(name.into(), Extern::Global(store.new_global(ty, bits)));
    }
    let limits = |min, max| Limits {
        min,
        max: Some(max),
    };
    let table = TableType {
        element: ValType::FuncRef,
        limits: limits(10, 20),
    };
    let table = store.new_table(table, 0).unwrap();
    out.insert("table".into(), Extern::Table(table));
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
                );
                assert!(same);
                (e.name.to_string(), export)
            })
            .collect())
    }

    fn export(&self, module: Option<wast::token::Id<'_>>, name: &str) -> Extern {
        let exports = module.map_or(&self.current, |id| &self.named[id.name()]);
        exports[name]
    }

    fn invoke(&mut self, invoke: &WastInvoke<'_>) -> Result<Vec<u64>, Trap> {
        let Extern::Func(func) = self.export(invoke.module, invoke.name) else {
            panic!("{} is no function", invoke.name);
        };
        let args: Vec<_> = invoke.args.iter().map(argument).collect();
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
                Extern::Global(g) => Ok(vec![self.store.global(g).value]),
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
                    Some(id) => self.definitions[id.name()].clone(),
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
                let exports = module.map_or(&self.current, |id| &self.named[id.name()]);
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
                if got.len() != results.len() || !got.iter().zip(&results).all(|(g, r)| is(*g, r)) {
                    return Err(format!("got {got:x?}, not {results:x?}"));
                }
            }
            WastDirective::AssertExhaustion { call, .. } => match self.invoke(&call) {
                Err(Trap::StackOverflow) => {}
                other => return Err(format!("not exhausted: {other:?}")),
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

fn argument(arg: &WastArg<'_>) -> u64 {
    let WastArg::Core(arg) = arg else {
        panic!("{arg:?}");
    };
    match arg {
        WastArgCore::I32(v) => u64::from(v.cast_unsigned()),
        WastArgCore::I64(v) => v.cast_unsigned(),
        WastArgCore::F32(v) => u64::from(v.bits),
        WastArgCore::F64(v) => v.bits,
        WastArgCore::RefNull(_) => 0,
        WastArgCore::RefExtern(v) => u64::from(*v) + 1,
        _ => panic!("{arg:?}"),
    }
}

fn is(got: u64, wanted: &WastRet<'_>) -> bool {
    let WastRet::Core(wanted) = wanted else {
        return false;
    };
    match wanted {
        WastRetCore::I32(v) => got == u64::from(v.cast_unsigned()),
        WastRetCore::I64(v) => got == v.cast_unsigned(),
        WastRetCore::F32(NanPattern::CanonicalNan) => got & 0x7fff_ffff == 0x7fc0_0000,
        WastRetCore::F32(NanPattern::ArithmeticNan) => got & 0x7fc0_0000 == 0x7fc0_0000,
        WastRetCore::F32(NanPattern::Value(v)) => got == u64::from(v.bits),
        WastRetCore::F64(NanPattern::CanonicalNan) => {
            got & (u64::MAX >> 1) == 0x7ff8_0000_0000_0000
        }
        WastRetCore::F64(NanPattern::ArithmeticNan) => {
            got & 0x7ff8_0000_0000_0000 == 0x7ff8_0000_0000_0000
        }
        WastRetCore::F64(NanPattern::Value(v)) => got == v.bits,
        WastRetCore::RefNull(_) => got == 0,
        WastRetCore::RefExtern(v) => v.is_none_or(|v| got == u64::from(v) + 1),
        WastRetCore::RefFunc(_) => got != 0,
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

/// WebAssembly 3.0 lets a memory's limits have 64 bits, so these encodings are right today.
const CHANGED: [&str; 2] = ["binary-leb128.wast:217:", "binary-leb128.wast:225:"];

fn check(files: Vec<TestFile<'static>>, at_least: usize) {
    let (passed, mut failed) = run_all(files);
    failed.retain(|f| !CHANGED.iter().any(|c| f.starts_with(c)));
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
fn version_two_without_vectors() {
    check(data::spec(SpecVersion::V2).collect(), 27_000);
}

#[test]
fn calculating_constant_expressions() {
    check(data::proposal(Proposal::ExtendedConst).collect(), 100);
}
