//! What a module may have from the engine if the page asks: the functions of `wasm:js-string`, and
//! strings as globals. (<https://webassembly.github.io/spec/js-api/#builtins>)
use boa_engine::{JsStr, JsString, JsValue};
use lode_wasm::{
    ExternType, FuncType, GlobalType, HeapType, Import, Module, RefType, Reference, Store, ValType,
};

/// The module that has the functions.
const MODULE: &str = "wasm:js-string";

/// The second argument of `new WebAssembly.Module`.
#[derive(Clone, Debug, Default)]
pub(super) struct Options {
    pub functions: bool,
    /// The module whose globals are strings: their own names.
    pub constants: Option<Box<str>>,
}

/// An import the page does not give.
pub(super) enum Given {
    Function(Builtin),
    String(JsString),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Builtin {
    Cast,
    Test,
    FromCharCodeArray,
    IntoCharCodeArray,
    FromCharCode,
    FromCodePoint,
    CharCodeAt,
    CodePointAt,
    Length,
    Concat,
    Substring,
    Equals,
    Compare,
}

/// A parameter or a result.
#[derive(Clone, Copy)]
enum Slot {
    Int,
    /// `externref`.
    Any,
    /// `(ref extern)`.
    Text,
    /// `(ref null (array (mut i16)))`.
    Units,
}

impl Builtin {
    fn named(name: &str) -> Option<(Self, &'static [Slot], Slot)> {
        use Slot::{Any, Int, Text, Units};
        Some(match name {
            "cast" => (Self::Cast, &[Any], Text),
            "test" => (Self::Test, &[Any], Int),
            "fromCharCodeArray" => (Self::FromCharCodeArray, &[Units, Int, Int], Text),
            "intoCharCodeArray" => (Self::IntoCharCodeArray, &[Any, Units, Int], Int),
            "fromCharCode" => (Self::FromCharCode, &[Int], Text),
            "fromCodePoint" => (Self::FromCodePoint, &[Int], Text),
            "charCodeAt" => (Self::CharCodeAt, &[Any, Int], Int),
            "codePointAt" => (Self::CodePointAt, &[Any, Int], Int),
            "length" => (Self::Length, &[Any], Int),
            "concat" => (Self::Concat, &[Any, Any], Text),
            "substring" => (Self::Substring, &[Any, Int, Int], Text),
            "equals" => (Self::Equals, &[Any, Any], Int),
            "compare" => (Self::Compare, &[Any, Any], Int),
            _ => return None,
        })
    }

    /// Calls it with the values, the first of which becomes the result. A failure is a trap.
    pub(super) fn call(
        self,
        store: &mut Store,
        externs: &mut super::Externs,
        values: &mut [u64],
    ) -> Result<(), &'static str> {
        let value = |i: usize| match Reference::of(values[i]) {
            Reference::Host(id) => externs.values[id as usize]
                .as_ref()
                .and_then(JsValue::as_string),
            _ => None,
        };
        let text = |i| value(i).ok_or("not a string");
        let int = |i: usize| values[i] as u32 as usize;
        let out = match self {
            Self::Cast => {
                text(0)?;
                return Ok(());
            }
            Self::Test => Out::Int(value(0).is_some().into()),
            Self::FromCharCodeArray => {
                let units = store.array_bytes(values[0]).ok_or("null array reference")?;
                let units = units
                    .get(int(1) * 2..(int(1) + int(2)) * 2)
                    .ok_or("out of bounds array access")?;
                let (units, _) = units.as_chunks();
                let units: Vec<u16> = units.iter().map(|u| u16::from_le_bytes(*u)).collect();
                Out::Text(JsString::from(&units[..]))
            }
            Self::IntoCharCodeArray => {
                let text = text(0)?;
                let units = store.array_bytes(values[1]).ok_or("null array reference")?;
                let units = units
                    .get_mut(int(2) * 2..(int(2) + text.len()) * 2)
                    .ok_or("out of bounds array access")?;
                let (units, _) = units.as_chunks_mut();
                for (to, unit) in units.iter_mut().zip(text.iter()) {
                    *to = unit.to_le_bytes();
                }
                Out::Int(text.len() as u32)
            }
            Self::FromCharCode => Out::Text(JsString::from(&[int(0) as u16][..])),
            Self::FromCodePoint => {
                let point = int(0) as u32;
                Out::Text(match char::from_u32(point) {
                    Some(c) => JsString::from(&*c.encode_utf16(&mut [0; 2])),
                    // One half of a pair.
                    None if point < 0x1_0000 => JsString::from(&[point as u16][..]),
                    None => return Err("not a code point"),
                })
            }
            Self::CharCodeAt => {
                let unit = text(0)?.as_str().get(int(1));
                Out::Int(unit.ok_or("index out of bounds")?.into())
            }
            Self::CodePointAt => {
                let text = text(0)?;
                let first = text.as_str().get(int(1)).ok_or("index out of bounds")?;
                let pair = [first, text.as_str().get(int(1) + 1).unwrap_or(0)];
                let point = char::decode_utf16(pair).next().and_then(Result::ok);
                Out::Int(point.map_or(u32::from(first), u32::from))
            }
            Self::Length => Out::Int(text(0)?.len() as u32),
            Self::Concat => Out::Text(JsString::concat(text(0)?.as_str(), text(1)?.as_str())),
            Self::Substring => {
                let text = text(0)?;
                let (start, end) = (int(1), int(2).min(text.len()));
                Out::Text(if start < end {
                    text.slice(start, end)
                } else {
                    JsString::default()
                })
            }
            Self::Equals => {
                // Null is equal to null alone.
                let one = |i| match values[i] {
                    0 => Ok(None),
                    _ => text(i).map(Some),
                };
                Out::Int((one(0)? == one(1)?).into())
            }
            Self::Compare => {
                let (a, b): (JsString, JsString) = (text(0)?, text(1)?);
                let order = compare(a.as_str(), b.as_str());
                Out::Int((order as i32).cast_unsigned())
            }
        };
        values[0] = match out {
            Out::Int(value) => value.into(),
            Out::Text(text) => externs.add(text.into()),
        };
        Ok(())
    }
}

enum Out {
    Int(u32),
    Text(JsString),
}

fn compare(a: JsStr<'_>, b: JsStr<'_>) -> std::cmp::Ordering {
    a.iter().cmp(b.iter())
}

const TEXT: ValType = ValType::Ref(RefType {
    nullable: false,
    heap: HeapType::Extern,
});

impl Options {
    /// What the engine gives for an import, or what is wrong with how the module declares it.
    pub(super) fn given(&self, module: &Module, import: &Import) -> Result<Option<Given>, String> {
        let wrong = || {
            Err(format!(
                "Import \"{}\" \"{}\" is not of the type of what the engine has",
                import.module,
                import.name.chars().take(100).collect::<String>()
            ))
        };
        if self.constants.as_deref() == Some(&*import.module) {
            return match import.ty {
                ExternType::Global(GlobalType {
                    value: ValType::EXTERN_REF | TEXT,
                    mutable: false,
                }) => Ok(Some(Given::String(JsString::from(&*import.name)))),
                _ => wrong(),
            };
        }
        if !self.functions || &*import.module != MODULE {
            return Ok(None);
        }
        let Some((builtin, params, result)) = Builtin::named(&import.name) else {
            return Ok(None);
        };
        match import.ty {
            ExternType::Func(ty) if fits(module, module.type_at(ty), params, result) => {
                Ok(Some(Given::Function(builtin)))
            }
            _ => wrong(),
        }
    }
}

fn fits(module: &Module, ty: &FuncType, params: &[Slot], result: Slot) -> bool {
    let is = |ty: ValType, slot: Slot| match slot {
        Slot::Int => ty == ValType::I32,
        Slot::Any => ty == ValType::EXTERN_REF,
        Slot::Text => ty == TEXT,
        Slot::Units => {
            matches!(ty, ValType::Ref(RefType { nullable: true, heap: HeapType::Defined(i) })
            if module.is_array_of_i16(i))
        }
    };
    ty.params.len() == params.len()
        && ty
            .params
            .iter()
            .zip(params)
            .all(|(ty, slot)| is(*ty, *slot))
        && matches!(&*ty.results, [ty] if is(*ty, result))
}
