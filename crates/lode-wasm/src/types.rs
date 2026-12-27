//! The types of values, functions and objects.
//!
//! In a [`Module`](crate::Module) a type refers to others by their index there. In a
//! [`Store`](crate::Store) every type has one number, whichever modules define it: types are the
//! same when their recursion groups are, member for member.
use std::{collections::HashMap, sync::LazyLock};

use crate::module::Error;

/// What a reference is to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeapType {
    Func,
    NoFunc,
    Extern,
    NoExtern,
    Any,
    Eq,
    I31,
    Struct,
    Array,
    None,
    Exn,
    NoExn,
    /// A type that is defined, by its number in the module or the store.
    Defined(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RefType {
    pub nullable: bool,
    pub heap: HeapType,
}

/// A value's type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    V128,
    Ref(RefType),
}

impl ValType {
    pub const FUNC_REF: Self = Self::Ref(RefType {
        nullable: true,
        heap: HeapType::Func,
    });
    pub const EXTERN_REF: Self = Self::Ref(RefType {
        nullable: true,
        heap: HeapType::Extern,
    });

    /// Its name in the JavaScript interface, or `ref` for a reference that has none there.
    pub const fn name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::V128 => "v128",
            Self::Ref(RefType {
                nullable: true,
                heap,
            }) => match heap {
                HeapType::Func => "funcref",
                HeapType::NoFunc => "nullfuncref",
                HeapType::Extern => "externref",
                HeapType::NoExtern => "nullexternref",
                HeapType::Any => "anyref",
                HeapType::Eq => "eqref",
                HeapType::I31 => "i31ref",
                HeapType::Struct => "structref",
                HeapType::Array => "arrayref",
                HeapType::None => "nullref",
                HeapType::Exn => "exnref",
                HeapType::NoExn => "nullexnref",
                HeapType::Defined(_) => "ref",
            },
            Self::Ref(_) => "ref",
        }
    }

    /// How many registers a value takes.
    pub const fn slots(self) -> usize {
        if matches!(self, Self::V128) { 2 } else { 1 }
    }

    pub const fn is_ref(self) -> bool {
        matches!(self, Self::Ref(_))
    }

    /// Whether there is a value to start with.
    pub const fn has_default(self) -> bool {
        !matches!(
            self,
            Self::Ref(RefType {
                nullable: false,
                ..
            })
        )
    }

    pub(crate) fn of(ty: wasmparser::ValType) -> Result<Self, Error> {
        Ok(match ty {
            wasmparser::ValType::I32 => Self::I32,
            wasmparser::ValType::I64 => Self::I64,
            wasmparser::ValType::F32 => Self::F32,
            wasmparser::ValType::F64 => Self::F64,
            wasmparser::ValType::V128 => Self::V128,
            wasmparser::ValType::Ref(r) => Self::Ref(RefType {
                nullable: r.is_nullable(),
                heap: HeapType::of(r.heap_type())?,
            }),
        })
    }

    /// A module's type as the store's; `ids` has the numbers of the module's types.
    #[must_use]
    pub fn resolve(self, ids: &[u32]) -> Self {
        match self {
            Self::Ref(r) => Self::Ref(r.resolve(ids)),
            other => other,
        }
    }

    fn map(self, f: &impl Fn(u32) -> u32) -> Self {
        match self {
            Self::Ref(RefType {
                nullable,
                heap: HeapType::Defined(i),
            }) => Self::Ref(RefType {
                nullable,
                heap: HeapType::Defined(f(i)),
            }),
            other => other,
        }
    }
}

impl RefType {
    pub(crate) fn resolve(self, ids: &[u32]) -> Self {
        let heap = match self.heap {
            HeapType::Defined(i) => HeapType::Defined(ids[i as usize]),
            other => other,
        };
        Self { heap, ..self }
    }
}

impl HeapType {
    pub(crate) fn of(ty: wasmparser::HeapType) -> Result<Self, Error> {
        use wasmparser::AbstractHeapType as A;
        Ok(match ty {
            wasmparser::HeapType::Abstract { shared: false, ty } => match ty {
                A::Func => Self::Func,
                A::NoFunc => Self::NoFunc,
                A::Extern => Self::Extern,
                A::NoExtern => Self::NoExtern,
                A::Any => Self::Any,
                A::Eq => Self::Eq,
                A::I31 => Self::I31,
                A::Struct => Self::Struct,
                A::Array => Self::Array,
                A::None => Self::None,
                A::Exn => Self::Exn,
                A::NoExn => Self::NoExn,
                _ => return Err(Error::unsupported("reference type")),
            },
            wasmparser::HeapType::Concrete(index) => {
                let index = index.as_module_index();
                Self::Defined(index.ok_or_else(|| Error::unsupported("reference type"))?)
            }
            _ => return Err(Error::unsupported("reference type")),
        })
    }
}

/// The registers that values of these types take.
pub(crate) fn slots(types: &[ValType]) -> usize {
    types.iter().map(|ty| ty.slots()).sum()
}

/// A function's parameters and results.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FuncType {
    pub params: Box<[ValType]>,
    pub results: Box<[ValType]>,
}

/// How a field or an element is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Storage {
    I8,
    I16,
    Value(ValType),
}

impl Storage {
    /// The bytes an element of an array takes.
    pub(crate) fn size(self) -> usize {
        match self {
            Self::I8 => 1,
            Self::I16 => 2,
            Self::Value(ValType::I32 | ValType::F32) => 4,
            Self::Value(ValType::V128) => 16,
            Self::Value(_) => 8,
        }
    }

    pub(crate) fn slots(self) -> usize {
        match self {
            Self::Value(ty) => ty.slots(),
            _ => 1,
        }
    }

    pub(crate) fn is_ref(self) -> bool {
        matches!(self, Self::Value(ValType::Ref(_)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Field {
    pub storage: Storage,
    pub mutable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Func(FuncType),
    Struct(Box<[Field]>),
    Array(Field),
}

/// A defined type.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SubType {
    pub kind: Kind,
    pub is_final: bool,
    pub parent: Option<u32>,
}

impl SubType {
    pub(crate) fn of(ty: &wasmparser::SubType) -> Result<Self, Error> {
        use wasmparser::{CompositeInnerType as C, StorageType as S};
        let field = |f: &wasmparser::FieldType| -> Result<Field, Error> {
            Ok(Field {
                storage: match f.element_type {
                    S::I8 => Storage::I8,
                    S::I16 => Storage::I16,
                    S::Val(ty) => Storage::Value(ValType::of(ty)?),
                },
                mutable: f.mutable,
            })
        };
        let all = |types: &[wasmparser::ValType]| -> Result<Box<[_]>, Error> {
            types.iter().map(|t| ValType::of(*t)).collect()
        };
        let kind = match &ty.composite_type.inner {
            C::Func(f) => Kind::Func(FuncType {
                params: all(f.params())?,
                results: all(f.results())?,
            }),
            C::Struct(s) => Kind::Struct(s.fields.iter().map(field).collect::<Result<_, _>>()?),
            C::Array(a) => Kind::Array(field(&a.0)?),
            C::Cont(_) => return Err(Error::unsupported("type")),
        };
        Ok(Self {
            kind,
            is_final: ty.is_final,
            parent: ty
                .supertype_idxs
                .first()
                .and_then(|p| p.unpack().as_module_index()),
        })
    }

    /// The same with other numbers for the types it refers to.
    fn map(&self, f: &impl Fn(u32) -> u32) -> Self {
        let field = |field: &Field| Field {
            storage: match field.storage {
                Storage::Value(ty) => Storage::Value(ty.map(f)),
                other => other,
            },
            ..*field
        };
        let all = |types: &[ValType]| types.iter().map(|ty| ty.map(f)).collect();
        Self {
            kind: match &self.kind {
                Kind::Func(ty) => Kind::Func(FuncType {
                    params: all(&ty.params),
                    results: all(&ty.results),
                }),
                Kind::Struct(fields) => Kind::Struct(fields.iter().map(field).collect()),
                Kind::Array(element) => Kind::Array(field(element)),
            },
            is_final: self.is_final,
            parent: self.parent.map(f),
        }
    }

    pub(crate) fn func(&self) -> &FuncType {
        match &self.kind {
            Kind::Func(ty) => ty,
            _ => &NOTHING,
        }
    }

    pub(crate) fn fields(&self) -> &[Field] {
        match &self.kind {
            Kind::Struct(fields) => fields,
            _ => &[],
        }
    }

    pub(crate) fn element(&self) -> Field {
        match self.kind {
            Kind::Array(field) => field,
            _ => Field {
                storage: Storage::I8,
                mutable: false,
            },
        }
    }
}

/// The type of no function; the validator has seen that a type that must be a function's is one.
static NOTHING: LazyLock<FuncType> = LazyLock::new(|| FuncType {
    params: Box::default(),
    results: Box::default(),
});

/// Marks the number of a type as one within the group that is looked up.
const OWN: u32 = 1 << 31;

#[derive(Debug)]
struct Known {
    ty: SubType,
    /// The types above it, the nearest first.
    above: Box<[u32]>,
}

/// The types of a store.
#[derive(Debug, Default)]
pub(crate) struct Types {
    all: Vec<Known>,
    groups: HashMap<Box<[SubType]>, u32>,
}

impl Types {
    pub(crate) fn get(&self, id: u32) -> &SubType {
        &self.all[id as usize].ty
    }

    pub(crate) fn is_func(&self, id: u32) -> bool {
        matches!(self.get(id).kind, Kind::Func(_))
    }

    /// The numbers of a module's types; `groups` has the sizes of its recursion groups.
    pub(crate) fn add(&mut self, types: &[SubType], groups: &[u32]) -> Box<[u32]> {
        let mut ids: Vec<u32> = Vec::with_capacity(types.len());
        for &size in groups {
            let from = ids.len();
            let group = types[from..from + size as usize].iter().map(|ty| {
                ty.map(&|i| match (i as usize).checked_sub(from) {
                    Some(own) => OWN | own as u32,
                    None => ids[i as usize],
                })
            });
            let first = self.group(group.collect());
            ids.extend(first..first + size);
        }
        ids.into()
    }

    /// The number of a function type whose own types have the numbers of this store.
    pub(crate) fn add_func(&mut self, ty: &FuncType) -> u32 {
        self.group(Box::new([SubType {
            kind: Kind::Func(ty.clone()),
            is_final: true,
            parent: None,
        }]))
    }

    fn group(&mut self, group: Box<[SubType]>) -> u32 {
        if let Some(&first) = self.groups.get(&group) {
            return first;
        }
        let first = self.all.len() as u32;
        for ty in &group {
            let ty = ty.map(&|i| if i & OWN == 0 { i } else { first + (i ^ OWN) });
            let above = ty.parent.map_or_else(Box::default, |parent| {
                let further = &self.all[parent as usize].above;
                std::iter::once(parent)
                    .chain(further.iter().copied())
                    .collect()
            });
            self.all.push(Known { ty, above });
        }
        self.groups.insert(group, first);
        first
    }

    #[inline]
    pub(crate) fn is_sub(&self, a: u32, b: u32) -> bool {
        a == b || self.all[a as usize].above.contains(&b)
    }

    pub(crate) fn fits(&self, a: ValType, b: ValType) -> bool {
        match (a, b) {
            (ValType::Ref(a), ValType::Ref(b)) => {
                (b.nullable || !a.nullable) && self.heap_fits(a.heap, b.heap)
            }
            _ => a == b,
        }
    }

    fn heap_fits(&self, a: HeapType, b: HeapType) -> bool {
        use HeapType as H;
        let kind = |id: u32| match self.get(id).kind {
            Kind::Func(_) => H::Func,
            Kind::Struct(_) => H::Struct,
            Kind::Array(_) => H::Array,
        };
        if a == b {
            return true;
        }
        match (a, b) {
            (H::Defined(a), H::Defined(b)) => self.is_sub(a, b),
            (H::Defined(a), b) => self.heap_fits(kind(a), b),
            (H::NoFunc, H::Defined(b)) => kind(b) == H::Func,
            (H::None, H::Defined(b)) => kind(b) != H::Func,
            (H::NoFunc, H::Func) | (H::NoExtern, H::Extern) | (H::NoExn, H::Exn) => true,
            (H::Eq | H::I31 | H::Struct | H::Array | H::None, H::Any)
            | (H::I31 | H::Struct | H::Array | H::None, H::Eq)
            | (H::None, H::I31 | H::Struct | H::Array) => true,
            _ => false,
        }
    }
}
