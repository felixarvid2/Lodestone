//! Decoding and validation: a [`Module`] is bytes that passed the validator, taken apart.
use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use wasmparser::{
    BinaryReader, CompositeInnerType, ElementItems, ElementKind, ExternalKind, FuncToValidate,
    FunctionBody, Operator, Parser, Payload, TypeRef, Validator, ValidatorResources, WasmFeatures,
};

use crate::{code::Code, translate};

/// A value's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    V128,
    FuncRef,
    ExternRef,
}

impl ValType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::V128 => "v128",
            Self::FuncRef => "funcref",
            Self::ExternRef => "externref",
        }
    }

    /// How many registers a value takes.
    pub const fn slots(self) -> usize {
        if matches!(self, Self::V128) { 2 } else { 1 }
    }

    pub const fn is_ref(self) -> bool {
        matches!(self, Self::FuncRef | Self::ExternRef)
    }

    fn of(ty: wasmparser::ValType) -> Result<Self, Error> {
        Ok(match ty {
            wasmparser::ValType::I32 => Self::I32,
            wasmparser::ValType::I64 => Self::I64,
            wasmparser::ValType::F32 => Self::F32,
            wasmparser::ValType::F64 => Self::F64,
            wasmparser::ValType::V128 => Self::V128,
            wasmparser::ValType::Ref(r) if r.is_func_ref() => Self::FuncRef,
            wasmparser::ValType::Ref(r) if r.is_extern_ref() => Self::ExternRef,
            _ => return Err(Error::unsupported("value type")),
        })
    }
}

/// A function's parameters and results.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FuncType {
    pub params: Box<[ValType]>,
    pub results: Box<[ValType]>,
}

/// The registers that values of these types take.
pub(crate) fn slots(types: &[ValType]) -> usize {
    types.iter().map(|ty| ty.slots()).sum()
}

/// The size of a memory (in pages of 64 KiB) or table (in elements).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub min: u64,
    pub max: Option<u64>,
    /// Whether its addresses are `i64`s.
    pub wide: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableType {
    pub element: ValType,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalType {
    pub value: ValType,
    pub mutable: bool,
}

/// What a module imports or exports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternType {
    /// An index into [`Module::types`].
    Func(u32),
    Table(TableType),
    Memory(Limits),
    Global(GlobalType),
}

impl ExternType {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Func(_) => "function",
            Self::Table(_) => "table",
            Self::Memory(_) => "memory",
            Self::Global(_) => "global",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Import {
    pub module: Box<str>,
    pub name: Box<str>,
    pub ty: ExternType,
}

#[derive(Clone, Debug)]
pub struct Export {
    pub name: Box<str>,
    pub ty: ExternType,
    /// The index among the module's functions, tables, memories or globals.
    pub index: u32,
}

/// An instruction of a constant expression.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Const {
    Value(u64),
    Vector(u128),
    Global(u32),
    Func(u32),
    Add32,
    Sub32,
    Mul32,
    Add64,
    Sub64,
    Mul64,
}

pub(crate) type ConstExpr = Box<[Const]>;

/// Where a segment goes when the module is instantiated.
#[derive(Clone, Debug)]
pub(crate) enum Target {
    /// The table or memory, and where in it.
    Active(u32, ConstExpr),
    Passive,
    /// An element segment that only declares its functions.
    Declared,
}

#[derive(Debug)]
pub(crate) struct Elements {
    pub target: Target,
    pub items: Box<[ConstExpr]>,
}

#[derive(Debug)]
pub(crate) struct Data {
    pub target: Target,
    pub bytes: Range<usize>,
}

pub(crate) struct Body {
    pub range: Range<usize>,
    pub code: OnceLock<Result<Code, Error>>,
}

/// Why bytes are not a module this engine runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(Box<str>);

impl Error {
    pub(crate) fn unsupported(what: &str) -> Self {
        Self(format!("unsupported {what}").into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<wasmparser::BinaryReaderError> for Error {
    fn from(e: wasmparser::BinaryReaderError) -> Self {
        Self(format!("{} @+{}", e.message(), e.offset()).into())
    }
}

/// The parts of WebAssembly this engine has: 2.0, and of 3.0 constant expressions that calculate,
/// tail calls, several memories, 64-bit addresses and relaxed vectors. What is not here fails
/// validation, so a page that asks finds out.
const FEATURES: WasmFeatures = WasmFeatures::MUTABLE_GLOBAL
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::FLOATS)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::SIMD)
    .union(WasmFeatures::RELAXED_SIMD)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::MULTI_MEMORY)
    .union(WasmFeatures::MEMORY64);

/// A validated module. Its functions are translated when they are first called.
pub struct Module {
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) types: Vec<FuncType>,
    pub(crate) imports: Vec<Import>,
    pub(crate) exports: Vec<Export>,
    /// The type of each function, the imported ones first; so for the next three.
    pub(crate) funcs: Vec<u32>,
    pub(crate) tables: Vec<(TableType, Option<ConstExpr>)>,
    pub(crate) memories: Vec<Limits>,
    pub(crate) globals: Vec<(GlobalType, ConstExpr)>,
    pub(crate) imported_funcs: usize,
    pub(crate) start: Option<u32>,
    pub(crate) elements: Vec<Elements>,
    pub(crate) data: Vec<Data>,
    pub(crate) bodies: Vec<Body>,
    custom: Vec<(Box<str>, Range<usize>)>,
}

impl fmt::Debug for Module {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Module({} bytes)", self.bytes.len())
    }
}

fn memory_limits(ty: wasmparser::MemoryType) -> Limits {
    Limits {
        min: ty.initial,
        max: ty.maximum,
        wide: ty.memory64,
    }
}

fn table_type(ty: wasmparser::TableType) -> Result<TableType, Error> {
    Ok(TableType {
        element: ValType::of(wasmparser::ValType::Ref(ty.element_type))?,
        limits: Limits {
            min: ty.initial,
            max: ty.maximum,
            wide: ty.table64,
        },
    })
}

fn global_type(ty: wasmparser::GlobalType) -> Result<GlobalType, Error> {
    Ok(GlobalType {
        value: ValType::of(ty.content_type)?,
        mutable: ty.mutable,
    })
}

fn const_expr(expr: &wasmparser::ConstExpr<'_>) -> Result<ConstExpr, Error> {
    let mut out = Vec::new();
    for op in expr.get_operators_reader() {
        out.push(match op? {
            Operator::I32Const { value } => Const::Value(u64::from(value.cast_unsigned())),
            Operator::I64Const { value } => Const::Value(value.cast_unsigned()),
            Operator::F32Const { value } => Const::Value(u64::from(value.bits())),
            Operator::F64Const { value } => Const::Value(value.bits()),
            Operator::V128Const { value } => Const::Vector(value.i128().cast_unsigned()),
            Operator::RefNull { .. } => Const::Value(0),
            Operator::RefFunc { function_index } => Const::Func(function_index),
            Operator::GlobalGet { global_index } => Const::Global(global_index),
            Operator::I32Add => Const::Add32,
            Operator::I32Sub => Const::Sub32,
            Operator::I32Mul => Const::Mul32,
            Operator::I64Add => Const::Add64,
            Operator::I64Sub => Const::Sub64,
            Operator::I64Mul => Const::Mul64,
            Operator::End => break,
            _ => return Err(Error::unsupported("constant expression")),
        });
    }
    Ok(out.into())
}

/// A range of the module's bytes, which are in memory.
fn at(range: Range<u64>) -> Range<usize> {
    range.start as usize..range.end as usize
}

/// Where `data`, which ends where `range` does, is.
fn tail(range: Range<u64>, data: &[u8]) -> Range<usize> {
    let end = range.end as usize;
    end - data.len()..end
}

impl Module {
    /// Decodes and validates `bytes`.
    pub fn new(bytes: &[u8]) -> Result<Self, Error> {
        let mut module = Self {
            bytes: bytes.into(),
            types: Vec::new(),
            imports: Vec::new(),
            exports: Vec::new(),
            funcs: Vec::new(),
            tables: Vec::new(),
            memories: Vec::new(),
            globals: Vec::new(),
            imported_funcs: 0,
            start: None,
            elements: Vec::new(),
            data: Vec::new(),
            bodies: Vec::new(),
            custom: Vec::new(),
        };
        let bytes = module.bytes.clone();
        let mut validator = Validator::new_with_features(FEATURES);
        let mut bodies: Vec<(FuncToValidate<ValidatorResources>, FunctionBody<'_>)> = Vec::new();
        for payload in Parser::new(0).parse_all(&bytes) {
            let payload = payload?;
            if let wasmparser::ValidPayload::Func(func, body) = validator.payload(&payload)? {
                bodies.push((func, body));
            }
            module.section(payload)?;
        }
        module.validate_bodies(bodies)?;
        Ok(module)
    }

    fn validate_bodies(
        &mut self,
        bodies: Vec<(FuncToValidate<ValidatorResources>, FunctionBody<'_>)>,
    ) -> Result<(), Error> {
        let mut allocations = wasmparser::FuncValidatorAllocations::default();
        for (func, body) in bodies {
            let mut validator = func.into_validator(allocations);
            validator.validate(&body)?;
            allocations = validator.into_allocations();
            self.bodies.push(Body {
                range: at(body.range()),
                code: OnceLock::new(),
            });
        }
        Ok(())
    }

    fn section(&mut self, payload: Payload<'_>) -> Result<(), Error> {
        match payload {
            Payload::TypeSection(reader) => {
                for group in reader {
                    for ty in group?.into_types() {
                        let CompositeInnerType::Func(f) = ty.composite_type.inner else {
                            return Err(Error::unsupported("type"));
                        };
                        let all = |types: &[wasmparser::ValType]| -> Result<Box<[_]>, Error> {
                            types.iter().map(|t| ValType::of(*t)).collect()
                        };
                        self.types.push(FuncType {
                            params: all(f.params())?,
                            results: all(f.results())?,
                        });
                    }
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import?;
                    let ty = match import.ty {
                        TypeRef::Func(ty) => {
                            self.funcs.push(ty);
                            self.imported_funcs += 1;
                            ExternType::Func(ty)
                        }
                        TypeRef::Table(ty) => {
                            let ty = table_type(ty)?;
                            self.tables.push((ty, None));
                            ExternType::Table(ty)
                        }
                        TypeRef::Memory(ty) => {
                            let limits = memory_limits(ty);
                            self.memories.push(limits);
                            ExternType::Memory(limits)
                        }
                        TypeRef::Global(ty) => {
                            let ty = global_type(ty)?;
                            self.globals.push((ty, Box::default()));
                            ExternType::Global(ty)
                        }
                        _ => return Err(Error::unsupported("import")),
                    };
                    self.imports.push(Import {
                        module: import.module.into(),
                        name: import.name.into(),
                        ty,
                    });
                }
            }
            Payload::FunctionSection(reader) => {
                for ty in reader {
                    self.funcs.push(ty?);
                }
            }
            Payload::TableSection(reader) => {
                for table in reader {
                    let table = table?;
                    let init = match &table.init {
                        wasmparser::TableInit::RefNull => None,
                        wasmparser::TableInit::Expr(e) => Some(const_expr(e)?),
                    };
                    self.tables.push((table_type(table.ty)?, init));
                }
            }
            Payload::MemorySection(reader) => {
                for ty in reader {
                    let ty = ty?;
                    self.memories.push(memory_limits(ty));
                }
            }
            Payload::GlobalSection(reader) => {
                for global in reader {
                    let global = global?;
                    self.globals
                        .push((global_type(global.ty)?, const_expr(&global.init_expr)?));
                }
            }
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export?;
                    let at = export.index as usize;
                    let ty = match export.kind {
                        ExternalKind::Func => ExternType::Func(self.funcs[at]),
                        ExternalKind::Table => ExternType::Table(self.tables[at].0),
                        ExternalKind::Memory => ExternType::Memory(self.memories[at]),
                        ExternalKind::Global => ExternType::Global(self.globals[at].0),
                        _ => return Err(Error::unsupported("export")),
                    };
                    self.exports.push(Export {
                        name: export.name.into(),
                        ty,
                        index: export.index,
                    });
                }
            }
            Payload::StartSection { func, .. } => self.start = Some(func),
            Payload::ElementSection(reader) => {
                for element in reader {
                    let element = element?;
                    let target = match element.kind {
                        ElementKind::Active {
                            table_index,
                            offset_expr,
                        } => Target::Active(table_index.unwrap_or(0), const_expr(&offset_expr)?),
                        ElementKind::Passive => Target::Passive,
                        ElementKind::Declared => Target::Declared,
                    };
                    let items = match element.items {
                        ElementItems::Functions(funcs) => funcs
                            .into_iter()
                            .map(|f| Ok(Box::from([Const::Func(f?)])))
                            .collect::<Result<_, Error>>()?,
                        ElementItems::Expressions(_, exprs) => exprs
                            .into_iter()
                            .map(|e| const_expr(&e?))
                            .collect::<Result<_, Error>>()?,
                    };
                    self.elements.push(Elements { target, items });
                }
            }
            Payload::DataSection(reader) => {
                for data in reader {
                    let data = data?;
                    let target = match data.kind {
                        wasmparser::DataKind::Active {
                            memory_index,
                            offset_expr,
                        } => Target::Active(memory_index, const_expr(&offset_expr)?),
                        wasmparser::DataKind::Passive => Target::Passive,
                    };
                    self.data.push(Data {
                        target,
                        bytes: tail(data.range, data.data),
                    });
                }
            }
            Payload::CustomSection(reader) => {
                self.custom
                    .push((reader.name().into(), tail(reader.range(), reader.data())));
            }
            _ => {}
        }
        Ok(())
    }

    pub fn imports(&self) -> &[Import] {
        &self.imports
    }

    pub fn exports(&self) -> &[Export] {
        &self.exports
    }

    pub fn types(&self) -> &[FuncType] {
        &self.types
    }

    /// The contents of the custom sections called `name`.
    pub fn custom_sections<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a [u8]> {
        self.custom
            .iter()
            .filter(move |(n, _)| **n == *name)
            .map(|(_, range)| &self.bytes[range.clone()])
    }

    /// The type of function `index`, imported or not.
    pub(crate) fn func_type(&self, index: u32) -> &FuncType {
        &self.types[self.funcs[index as usize] as usize]
    }

    /// The code of the function `index` places after the imported ones.
    #[inline]
    pub(crate) fn code(&self, index: usize) -> Result<&Code, &Error> {
        let body = &self.bodies[index];
        match body.code.get() {
            Some(code) => code.as_ref(),
            None => body
                .code
                .get_or_init(|| self.translate(index, &body.range))
                .as_ref(),
        }
    }

    #[cold]
    fn translate(&self, index: usize, range: &Range<usize>) -> Result<Code, Error> {
        let reader = BinaryReader::new(&self.bytes[range.clone()], range.start as u64);
        let ty = self.func_type((self.imported_funcs + index) as u32);
        translate::function(self, ty, &FunctionBody::new(reader))
    }
}
