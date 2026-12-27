//! Decoding and validation: a [`Module`] is bytes that passed the validator, taken apart.
use std::{
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

use wasmparser::{
    BinaryReader, ElementItems, ElementKind, ExternalKind, FuncToValidate, FunctionBody, Operator,
    Parser, Payload, TypeRef, Validator, ValidatorResources, WasmFeatures,
};

use crate::{
    code::Code,
    heap::HeapOp,
    translate,
    types::{Field, FuncType, Kind, RefType, Storage, SubType, ValType},
};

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
    /// The type of a function whose parameters are what an exception holds.
    Tag(u32),
}

impl ExternType {
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Func(_) => "function",
            Self::Table(_) => "table",
            Self::Memory(_) => "memory",
            Self::Global(_) => "global",
            Self::Tag(_) => "tag",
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
    /// The index among the module's functions, tables, memories, globals or tags.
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
    /// An operation on this many values, which gives one.
    Heap(HeapOp, u32),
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

/// The parts of WebAssembly this engine has: 3.0, and the exceptions that browsers had before it.
/// What is not here (threads) fails validation, so a page that asks finds out.
const FEATURES: WasmFeatures = WasmFeatures::MUTABLE_GLOBAL
    .union(WasmFeatures::SATURATING_FLOAT_TO_INT)
    .union(WasmFeatures::SIGN_EXTENSION)
    .union(WasmFeatures::REFERENCE_TYPES)
    .union(WasmFeatures::MULTI_VALUE)
    .union(WasmFeatures::BULK_MEMORY)
    .union(WasmFeatures::FLOATS)
    .union(WasmFeatures::GC_TYPES)
    .union(WasmFeatures::FUNCTION_REFERENCES)
    .union(WasmFeatures::GC)
    .union(WasmFeatures::EXCEPTIONS)
    .union(WasmFeatures::LEGACY_EXCEPTIONS)
    .union(WasmFeatures::EXTENDED_CONST)
    .union(WasmFeatures::SIMD)
    .union(WasmFeatures::RELAXED_SIMD)
    .union(WasmFeatures::TAIL_CALL)
    .union(WasmFeatures::MULTI_MEMORY)
    .union(WasmFeatures::MEMORY64);

/// A validated module. Its functions are translated when they are first called.
pub struct Module {
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) types: Vec<SubType>,
    /// The sizes of the recursion groups the types are in.
    pub(crate) groups: Vec<u32>,
    pub(crate) imports: Vec<Import>,
    pub(crate) exports: Vec<Export>,
    /// The type of each function, the imported ones first; so for the next three.
    pub(crate) funcs: Vec<u32>,
    pub(crate) tables: Vec<(TableType, Option<ConstExpr>)>,
    pub(crate) memories: Vec<Limits>,
    pub(crate) globals: Vec<(GlobalType, ConstExpr)>,
    /// The type of each tag.
    pub(crate) tags: Vec<u32>,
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

/// The operation on objects that an instruction is, and the registers of its operands and its
/// result.
pub(crate) fn heap_op(
    types: &[SubType],
    op: &Operator<'_>,
) -> Result<Option<(HeapOp, usize, ValType)>, Error> {
    use crate::{heap::Narrow, types::Storage};
    const REF: ValType = ValType::EXTERN_REF;
    // Any type of one register without a sign stands for the others.
    let kind = |storage: Storage| match storage {
        Storage::Value(ty) => ty,
        _ => ValType::I32,
    };
    let element = |ty: u32| types[ty as usize].element().storage;
    let get = |ty: u32, field: u32, signed: bool| {
        let fields = types[ty as usize].fields();
        let slot: usize = fields[..field as usize]
            .iter()
            .map(|f| f.storage.slots())
            .sum();
        let storage = fields[field as usize].storage;
        let op = HeapOp::StructGet {
            slot: slot as u32,
            vector: storage.slots() == 2,
            narrow: Narrow::of(storage, signed),
        };
        (op, 1, kind(storage))
    };
    let array_get = |ty: u32, signed: bool| {
        let storage = element(ty);
        let narrow = Narrow::of(storage, signed);
        (HeapOp::ArrayGet { narrow }, 2, kind(storage))
    };
    let cast = |nullable: bool, heap: wasmparser::HeapType| -> Result<_, Error> {
        let heap = crate::HeapType::of(heap)?;
        let to = RefType { nullable, heap };
        Ok((HeapOp::Cast { to }, 1, REF))
    };
    Ok(Some(match *op {
        Operator::StructNew {
            struct_type_index: ty,
        } => {
            let fields = types[ty as usize].fields().iter();
            let n = fields.map(|f| f.storage.slots()).sum();
            (HeapOp::StructNew { ty }, n, REF)
        }
        Operator::StructNewDefault {
            struct_type_index: ty,
        } => (HeapOp::StructNewDefault { ty }, 0, REF),
        Operator::StructGet {
            struct_type_index,
            field_index,
        }
        | Operator::StructGetU {
            struct_type_index,
            field_index,
        } => get(struct_type_index, field_index, false),
        Operator::StructGetS {
            struct_type_index,
            field_index,
        } => get(struct_type_index, field_index, true),
        Operator::ArrayNew {
            array_type_index: ty,
        } => (HeapOp::ArrayNew { ty }, 1 + element(ty).slots(), REF),
        Operator::ArrayNewDefault {
            array_type_index: ty,
        } => (HeapOp::ArrayNewDefault { ty }, 1, REF),
        Operator::ArrayNewFixed {
            array_type_index: ty,
            array_size: n,
        } => {
            let slots = n as usize * element(ty).slots();
            (HeapOp::ArrayNewFixed { ty, n }, slots, REF)
        }
        Operator::ArrayNewData {
            array_type_index: ty,
            array_data_index: data,
        } => (HeapOp::ArrayNewData { ty, data }, 2, REF),
        Operator::ArrayNewElem {
            array_type_index: ty,
            array_elem_index: elem,
        } => (HeapOp::ArrayNewElem { ty, elem }, 2, REF),
        Operator::ArrayGet { array_type_index } | Operator::ArrayGetU { array_type_index } => {
            array_get(array_type_index, false)
        }
        Operator::ArrayGetS { array_type_index } => array_get(array_type_index, true),
        Operator::ArrayLen => (HeapOp::ArrayLen, 1, ValType::I32),
        Operator::RefI31 => (HeapOp::RefI31, 1, REF),
        Operator::I31GetS => (HeapOp::I31Get { signed: true }, 1, ValType::I32),
        Operator::I31GetU => (HeapOp::I31Get { signed: false }, 1, ValType::I32),
        Operator::RefCastNonNull { hty } => cast(false, hty)?,
        Operator::RefCastNullable { hty } => cast(true, hty)?,
        _ => return Ok(None),
    }))
}

/// The same for those that give nothing.
pub(crate) fn heap_store(types: &[SubType], op: &Operator<'_>) -> Option<(HeapOp, usize)> {
    let slots = |ty: u32| types[ty as usize].element().storage.slots();
    Some(match *op {
        Operator::StructSet {
            struct_type_index,
            field_index,
        } => {
            let fields = types[struct_type_index as usize].fields();
            let (before, field) = (
                &fields[..field_index as usize],
                fields[field_index as usize],
            );
            let slots = field.storage.slots();
            let op = HeapOp::StructSet {
                slot: before.iter().map(|f| f.storage.slots()).sum::<usize>() as u32,
                vector: slots == 2,
                mask: crate::heap::mask(field.storage),
            };
            (op, 1 + slots)
        }
        Operator::ArraySet { array_type_index } => (HeapOp::ArraySet, 2 + slots(array_type_index)),
        Operator::ArrayFill { array_type_index } => {
            let slots = slots(array_type_index);
            (HeapOp::ArrayFill { vector: slots == 2 }, 3 + slots)
        }
        Operator::ArrayCopy { .. } => (HeapOp::ArrayCopy, 5),
        Operator::ArrayInitData {
            array_data_index: data,
            ..
        } => (HeapOp::ArrayInitData { data }, 4),
        Operator::ArrayInitElem {
            array_elem_index: elem,
            ..
        } => (HeapOp::ArrayInitElem { elem }, 4),
        _ => return None,
    })
}

fn const_expr(types: &[SubType], expr: &wasmparser::ConstExpr<'_>) -> Result<ConstExpr, Error> {
    let mut out = Vec::new();
    for op in expr.get_operators_reader() {
        let op = op?;
        if let Some((op, n, _)) = heap_op(types, &op)? {
            out.push(Const::Heap(op, n as u32));
            continue;
        }
        out.push(match op {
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
            Operator::AnyConvertExtern | Operator::ExternConvertAny => continue,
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
            groups: Vec::new(),
            imports: Vec::new(),
            exports: Vec::new(),
            funcs: Vec::new(),
            tables: Vec::new(),
            memories: Vec::new(),
            globals: Vec::new(),
            tags: Vec::new(),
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
                    let types = group?.into_types();
                    self.groups.push(types.len() as u32);
                    for ty in types {
                        self.types.push(SubType::of(&ty)?);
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
                        TypeRef::Tag(ty) => {
                            self.tags.push(ty.func_type_idx);
                            ExternType::Tag(ty.func_type_idx)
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
                        wasmparser::TableInit::Expr(e) => Some(const_expr(&self.types, e)?),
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
            Payload::TagSection(reader) => {
                for ty in reader {
                    self.tags.push(ty?.func_type_idx);
                }
            }
            Payload::GlobalSection(reader) => {
                for global in reader {
                    let global = global?;
                    self.globals.push((
                        global_type(global.ty)?,
                        const_expr(&self.types, &global.init_expr)?,
                    ));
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
                        ExternalKind::Tag => ExternType::Tag(self.tags[at]),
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
                        } => Target::Active(
                            table_index.unwrap_or(0),
                            const_expr(&self.types, &offset_expr)?,
                        ),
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
                            .map(|e| const_expr(&self.types, &e?))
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
                        } => Target::Active(memory_index, const_expr(&self.types, &offset_expr)?),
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

    /// The function type at `index` among the module's types.
    pub fn type_at(&self, index: u32) -> &FuncType {
        self.types[index as usize].func()
    }

    /// Whether a type is `(array (mut i16))`, alone in its group and without subtypes.
    pub fn is_array_of_i16(&self, index: u32) -> bool {
        let mut first = 0;
        let alone = self.groups.iter().any(|size| {
            first += size;
            *size == 1 && first == index + 1
        });
        let ty = &self.types[index as usize];
        let field = Field {
            storage: Storage::I16,
            mutable: true,
        };
        alone
            && ty.is_final
            && ty.parent.is_none()
            && matches!(ty.kind, Kind::Array(f) if f == field)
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
        self.type_at(self.funcs[index as usize])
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
