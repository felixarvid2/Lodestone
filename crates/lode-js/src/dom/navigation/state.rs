//! Bounded copies of script data. Store a graph of indices, with no
//! references to objects from a page that may have been unloaded.

use std::{collections::HashMap, sync::Arc};

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
    property::PropertyKey,
};

use super::super::{errors::exception, illegal, storage::indexed::Key, web::wasm};
use boa_engine::{
    JsBigInt, Script, Source,
    object::builtins::{JsArrayBuffer, JsProxy},
};

struct Codec(JsObject);

pub(in crate::dom) fn install_copier(ctx: &mut Context, blob: JsValue) -> JsResult<()> {
    let factory =
        Script::parse(Source::from_bytes(include_str!("clone.js")), None, ctx)?.evaluate(ctx)?;
    let f = factory
        .as_callable()
        .ok_or_else(illegal)?
        .call(&JsValue::undefined(), &[blob], ctx)?;
    ctx.insert_data(Codec(f.as_callable().ok_or_else(illegal)?));
    Ok(())
}

/// The record of what the lazy bindings add to the codec (`clones` in `primordials.js`).
struct Lent(JsObject);

/// Lets the codec copy what a lazy binding defines, once `ensure` ran: `ImageData` ("canvas") and
/// `WebAssembly.Module` ("wasm").
pub(in crate::dom) fn lend(
    ctx: &mut Context,
    record: &JsObject,
    name: &str,
    ensure: JsObject,
) -> JsResult<()> {
    let lent = record
        .get(js_string!("clones"), ctx)?
        .as_object()
        .ok_or_else(illegal)?;
    lent.set(JsString::from(name), ensure, true, ctx)?;
    ctx.insert_data(Lent(lent));
    Ok(())
}

/// Calls the codec with `args` and what the lazy bindings lent it.
fn codec<const N: usize>(ctx: &mut Context, args: [JsValue; N]) -> JsResult<JsValue> {
    let f = ctx.get_data::<Codec>().ok_or_else(illegal)?.0.clone();
    let lent = ctx.get_data::<Lent>().map(|l| l.0.clone());
    let mut all = Vec::with_capacity(N + 1);
    all.push(lent.map_or_else(JsValue::null, JsValue::from));
    all.extend(args);
    f.call(&JsValue::undefined(), &all, ctx)
}

/// Whether `o` is a plain object by its prototype too, so that no codec has to look at it.
fn plain(o: &JsObject, ctx: &mut Context) -> JsResult<bool> {
    let Some(proto) = o.get_prototype_of(ctx)? else {
        return Ok(true);
    };
    let object = ctx.intrinsics().constructors().object().prototype();
    Ok(JsObject::equals(&proto, &object))
}

pub const MAX_STATE_BYTES: usize = 1 << 20;
/// The most a copy may charge that script gets back or sends: `structuredClone` and messages.
pub(in crate::dom) const MAX_DATA_BYTES: usize = 16 << 20;
/// The most properties and entries in one copy.
const MAX_ITEMS: usize = 1 << 18;

#[derive(Clone, Debug)]
pub struct HistoryState(Arc<Graph>);

#[derive(Debug)]
struct Graph {
    charge: usize,
    root: Value,
    nodes: Vec<Node>,
}

#[derive(Debug, Default)]
struct Node {
    bytes: Option<Vec<u8>>,
    module: Option<Arc<lode_wasm::Module>>,
    kind: String,
    fields: Vec<Value>,
    length: Option<u32>,
    properties: Vec<(Vec<u16>, Value)>,
}

#[derive(Debug)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    // Boa BigInts hold a thread-local Rc. Only owned digits cross a realm.
    BigInt(String),
    Text(Vec<u16>),
    Ref(usize),
    Port(usize),
}

struct Writer<'a> {
    proto: &'a JsObject,
    left: usize,
    ids: HashMap<JsObject, usize>,
    ports: &'a [JsObject],
    todo: Vec<(JsObject, usize)>,
    depth: usize,
    items: usize,
    /// Modules can be copied: the copy is for a script that runs now, and is not stored.
    modules: bool,
}

impl Writer<'_> {
    fn charge(&mut self, n: usize) -> JsResult<()> {
        self.left = self.left.checked_sub(n).ok_or_else(|| {
            exception(
                self.proto,
                "QuotaExceededError",
                "the data is too large to copy",
            )
        })?;
        Ok(())
    }

    fn text(&mut self, s: &JsString) -> JsResult<Vec<u16>> {
        self.charge(s.len().saturating_mul(2))?;
        Ok(s.iter().collect())
    }

    fn value(&mut self, v: &JsValue) -> JsResult<Value> {
        self.charge(8)?;
        if v.is_null() {
            return Ok(Value::Null);
        }
        if v.is_undefined() {
            return Ok(Value::Undefined);
        }
        if let Some(b) = v.as_boolean() {
            return Ok(Value::Bool(b));
        }
        if let Some(n) = v.as_number() {
            return Ok(Value::Number(n));
        }
        if let Some(s) = v.as_string() {
            return self.text(&s).map(Value::Text);
        }
        if let Some(n) = v.as_bigint() {
            let digits = n.to_string_radix(16);
            self.charge(digits.len())?;
            return Ok(Value::BigInt(digits));
        }
        if let Some(o) = v.as_object()
            && !o.is_callable()
            && JsProxy::from_object(o.clone()).is_err()
        {
            if let Some(i) = self.ports.iter().position(|p| JsObject::equals(p, &o)) {
                return Ok(Value::Port(i));
            }
            if self.depth >= 64 && !self.ids.contains_key(&o) {
                return Err(exception(
                    self.proto,
                    "QuotaExceededError",
                    "Clone depth exceeded",
                ));
            }
            let id = *self.ids.entry(o.clone()).or_insert_with(|| {
                self.todo.push((o, self.depth + 1));
                self.todo.len() - 1
            });
            return Ok(Value::Ref(id));
        }
        Err(exception(
            self.proto,
            "DataCloneError",
            "Value cannot be cloned",
        ))
    }

    fn node(&mut self, o: &JsObject, ctx: &mut Context) -> JsResult<Node> {
        if let Ok(buf) = JsArrayBuffer::from_object(o.clone()) {
            let data = buf
                .to_vec(ctx)
                .ok_or_else(|| exception(self.proto, "DataCloneError", "Detached buffer"))?;
            self.charge(data.len())?;
            return Ok(Node {
                bytes: Some(data),
                ..Default::default()
            });
        }
        if let Some(module) = wasm::module_of(o) {
            if !self.modules {
                let message = "A WebAssembly.Module cannot be stored";
                return Err(exception(self.proto, "DataCloneError", message));
            }
            return Ok(Node {
                module: Some(module),
                ..Default::default()
            });
        }
        let ordinary = o.is_ordinary();
        if !o.is_array() && !(ordinary && plain(o, ctx)?) {
            let info = codec(ctx, [0.into(), o.clone().into(), ordinary.into()])?;
            if let Some(obj) = info.as_object() {
                let a = JsArray::from_object(obj)?;
                let kind = a
                    .get(0u32, ctx)?
                    .as_string()
                    .ok_or_else(illegal)?
                    .to_std_string_lossy();
                let n = a.length(ctx)? as usize - 1;
                self.items += n;
                if self.items > MAX_ITEMS {
                    return Err(exception(
                        self.proto,
                        "QuotaExceededError",
                        "Too many entries",
                    ));
                }
                let mut fields = Vec::with_capacity(n);
                for i in 1..=n {
                    fields.push(self.value(&a.get(i as u32, ctx)?)?)
                }
                return Ok(Node {
                    kind,
                    fields,
                    ..Default::default()
                });
            }
            if !ordinary {
                return Err(exception(
                    self.proto,
                    "DataCloneError",
                    "Unsupported object",
                ));
            }
        }
        let length = if o.is_array() {
            let n = o
                .get(js_string!("length"), ctx)?
                .as_number()
                .unwrap_or_default() as u32;
            self.charge(n as usize)?;
            Some(n)
        } else {
            None
        };
        // Avoid allocating an entire property list for dense indexed objects
        // just to reject it. The length check alone misses ordinary objects.
        let left = MAX_ITEMS - self.items;
        if o.element_indices(left + 1, ctx)?.len() > left {
            return Err(exception(
                self.proto,
                "QuotaExceededError",
                "too many properties to copy",
            ));
        }
        let keys = o.own_property_keys(ctx)?;
        self.items += keys.len();
        if self.items > MAX_ITEMS {
            return Err(exception(
                self.proto,
                "QuotaExceededError",
                "too many properties to copy",
            ));
        }
        let mut properties = Vec::new();
        for key in keys {
            if matches!(key, PropertyKey::Symbol(_)) {
                continue;
            }
            let Some(descriptor) = o.get_own_property(key.clone(), ctx)? else {
                continue;
            };
            if descriptor.enumerable() != Some(true) {
                continue;
            }
            let v = match descriptor.value() {
                Some(v) => v.clone(),
                None => o.get(key.clone(), ctx)?,
            };
            let k = match key {
                PropertyKey::String(s) => self.text(&s)?,
                _ => self.text(&JsString::from(key.to_string()))?,
            };
            properties.push((k, self.value(&v)?));
        }
        Ok(Node {
            length,
            properties,
            ..Default::default()
        })
    }
}

impl HistoryState {
    pub(in crate::dom) fn copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
    ) -> JsResult<Self> {
        Self::bounded_copy(value, proto, ctx, &[], MAX_STATE_BYTES)
    }

    /// A copy to keep (`StructuredSerializeForStorage`).
    pub(in crate::dom) fn bounded_copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        ports: &[JsObject],
        available: usize,
    ) -> JsResult<Self> {
        Self::make(value, proto, ctx, (ports, false), available)
    }

    /// A copy for another script, or the same one.
    pub(in crate::dom) fn message_copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        ports: &[JsObject],
        available: usize,
    ) -> JsResult<Self> {
        Self::make(value, proto, ctx, (ports, true), available)
    }

    fn make(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
        (ports, modules): (&[JsObject], bool),
        available: usize,
    ) -> JsResult<Self> {
        let limit = available.min(MAX_DATA_BYTES);
        let mut writer = Writer {
            ports,
            proto,
            left: limit,
            ids: HashMap::new(),
            todo: vec![],
            depth: 0,
            items: 0,
            modules,
        };
        let root = writer.value(value)?;
        let mut nodes = Vec::new();
        while let Some((obj, depth)) = writer.todo.get(nodes.len()).cloned() {
            writer.depth = depth;
            nodes.push(writer.node(&obj, ctx)?);
        }
        Ok(Self(Arc::new(Graph {
            root,
            nodes,
            charge: limit - writer.left,
        })))
    }
    pub(in crate::dom) fn charge(&self) -> usize {
        self.0.charge
    }
    /// Whether a module is in it, which only scripts of the same origin can have.
    pub(in crate::dom) fn holds_module(&self) -> bool {
        self.0.nodes.iter().any(|n| n.module.is_some())
    }
    /// What another origin gets of a copy it cannot have: reading it fails.
    pub(in crate::dom) fn unreadable() -> Self {
        Self(Arc::new(Graph {
            charge: 0,
            root: Value::Ref(0),
            nodes: vec![Node {
                kind: "Nothing".into(),
                ..Default::default()
            }],
        }))
    }
    /// Whether `self` and `other` are the same copy.
    pub(in crate::dom) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(in crate::dom) fn read(&self, ctx: &mut Context) -> JsResult<JsValue> {
        self.read_with_ports(ctx, &[])
    }
    pub(in crate::dom) fn read_with_ports(
        &self,
        ctx: &mut Context,
        ports: &[JsObject],
    ) -> JsResult<JsValue> {
        let mut objects = Vec::with_capacity(self.0.nodes.len());
        for node in &self.0.nodes {
            let o = if let Some(bytes) = &node.bytes {
                let b = JsArrayBuffer::from_bytes(bytes, ctx)?;
                JsObject::from(b)
            } else if let Some(module) = &node.module {
                wasm::handle(module.clone())
            } else if let Some(len) = node.length {
                let array = JsArray::new(ctx)?;
                array.set(js_string!("length"), len, true, ctx)?;
                JsObject::from(array)
            } else {
                JsObject::with_object_proto(ctx.intrinsics())
            };
            objects.push(o);
        }
        let decode = |v: &Value, objects: &[JsObject]| -> JsValue {
            match v {
                Value::Null => JsValue::null(),
                Value::Undefined => JsValue::undefined(),
                Value::Bool(b) => (*b).into(),
                Value::Number(n) => (*n).into(),
                Value::BigInt(n) => JsBigInt::from_string_radix(n, 16)
                    .expect("stored hexadecimal integer")
                    .into(),
                Value::Text(s) => JsString::from(s.as_slice()).into(),
                Value::Ref(idx) => objects[*idx].clone().into(),
                Value::Port(idx) => ports
                    .get(*idx)
                    .cloned()
                    .map(JsValue::from)
                    .unwrap_or_default(),
            }
        };
        // Buffers and arrays exist before views. Populate containers and
        // error causes only after every identity is available, including cycles.
        for mode in [1, 2] {
            for (i, node) in self.0.nodes.iter().enumerate() {
                if node.kind.is_empty()
                    || (mode == 2 && !matches!(node.kind.as_str(), "Map" | "Set" | "Error"))
                {
                    continue;
                }
                let values =
                    JsArray::from_iter(node.fields.iter().map(|v| decode(v, &objects)), ctx);
                let out = codec(
                    ctx,
                    [
                        mode.into(),
                        objects[i].clone().into(),
                        JsString::from(node.kind.as_str()).into(),
                        values.into(),
                    ],
                )?;
                if mode == 1 {
                    objects[i] = out.as_object().ok_or_else(illegal)?;
                }
            }
        }
        for (o, node) in objects.iter().zip(&self.0.nodes) {
            for (key, value) in &node.properties {
                o.create_data_property_or_throw(
                    JsString::from(key.as_slice()),
                    decode(value, &objects),
                    ctx,
                )?;
            }
        }
        Ok(decode(&self.0.root, &objects))
    }
}

// IndexedDB keys, between a copy and the form that the database orders.
impl HistoryState {
    /// The key that a copy of a validated key holds.
    pub(in crate::dom) fn to_key(&self) -> Option<Key> {
        fn key(g: &Graph, v: &Value, depth: usize) -> Option<Key> {
            Some(match v {
                Value::Number(n) => Key::Number(*n),
                Value::Text(s) => Key::Text(s.clone()),
                Value::Ref(index) if depth < 16 => {
                    let n = g.nodes.get(*index)?;
                    if let Some(bytes) = &n.bytes {
                        Key::Binary(bytes.clone())
                    } else if n.length.is_some() {
                        let items = n.properties.iter();
                        let items = items.map(|(_, v)| key(g, v, depth + 1));
                        Key::Array(items.collect::<Option<_>>()?)
                    } else {
                        match (n.kind.as_str(), n.fields.first()) {
                            ("Date", Some(Value::Number(time))) => Key::Date(*time),
                            _ => return None,
                        }
                    }
                }
                _ => return None,
            })
        }
        key(&self.0, &self.0.root, 0)
    }

    /// A copy that reads as `key`.
    pub(in crate::dom) fn from_key(key: Key) -> Self {
        fn value(key: Key, nodes: &mut Vec<Node>) -> Value {
            let mut node = Node::default();
            match key {
                Key::Number(n) => return Value::Number(n),
                Key::Text(s) => return Value::Text(s),
                Key::Date(time) => {
                    node.kind = "Date".into();
                    node.fields = vec![Value::Number(time)];
                }
                Key::Binary(bytes) => node.bytes = Some(bytes),
                Key::Array(items) => {
                    node.length = Some(items.len() as u32);
                    for (i, item) in items.into_iter().enumerate() {
                        let name = i.to_string().encode_utf16().collect();
                        node.properties.push((name, value(item, nodes)));
                    }
                }
            }
            nodes.push(node);
            Value::Ref(nodes.len() - 1)
        }
        let mut nodes = Vec::new();
        let root = value(key, &mut nodes);
        Self(Arc::new(Graph {
            root,
            nodes,
            charge: 0,
        }))
    }
}

// The cross-process subset is a tree of plain JSON values. Keep the
// structured-clone graph private: no port ids, codec tags or untrusted
// graph indices ever enter the deserializer.
impl HistoryState {
    pub(in crate::dom) fn to_remote(&self) -> Option<String> {
        use serde_json::Value as Json;
        fn encode(g: &Graph, v: &Value, seen: &mut [bool], depth: usize) -> Option<Json> {
            if depth > 24 {
                return None;
            }
            Some(match v {
                Value::Null => Json::Null,
                Value::Bool(b) => Json::Bool(*b),
                Value::Number(n) => Json::Number(serde_json::Number::from_f64(*n)?),
                Value::Text(s) => Json::String(String::from_utf16(s).ok()?),
                Value::Ref(index) => {
                    if std::mem::replace(seen.get_mut(*index)?, true) {
                        return None;
                    }
                    let n = g.nodes.get(*index)?;
                    if n.bytes.is_some() || n.module.is_some() || !n.kind.is_empty() {
                        return None;
                    }
                    if let Some(len) = n.length {
                        if len as usize != n.properties.len() {
                            return None;
                        }
                        let mut array = Vec::new();
                        for (i, (key, val)) in n.properties.iter().enumerate() {
                            if String::from_utf16(key).ok()? != i.to_string() {
                                return None;
                            }
                            array.push(encode(g, val, seen, depth + 1)?);
                        }
                        Json::Array(array)
                    } else {
                        let mut map = serde_json::Map::new();
                        for (key, val) in &n.properties {
                            map.insert(
                                String::from_utf16(key).ok()?,
                                encode(g, val, seen, depth + 1)?,
                            );
                        }
                        Json::Object(map)
                    }
                }
                _ => return None,
            })
        }
        if self.charge() > 32768 || self.0.nodes.len() > 1024 {
            return None;
        }
        let data = encode(
            &self.0,
            &self.0.root,
            &mut vec![false; self.0.nodes.len()],
            0,
        )?;
        let text = serde_json::to_string(&data).ok()?;
        (text.len() <= 4096).then_some(text)
    }
    pub(in crate::dom) fn from_remote(s: &str) -> Option<Self> {
        use serde_json::Value as Json;
        fn decode(v: Json, nodes: &mut Vec<Node>, depth: usize) -> Option<Value> {
            if depth > 24 || nodes.len() >= 1024 {
                return None;
            }
            let mut node = Node::default();
            match v {
                Json::Null => return Some(Value::Null),
                Json::Bool(b) => return Some(Value::Bool(b)),
                Json::Number(n) => return Some(Value::Number(n.as_f64()?)),
                Json::String(s) => return Some(Value::Text(s.encode_utf16().collect())),
                Json::Array(values) => {
                    node.length = Some(values.len() as u32);
                    for (i, item) in values.into_iter().enumerate() {
                        node.properties.push((
                            i.to_string().encode_utf16().collect(),
                            decode(item, nodes, depth + 1)?,
                        ));
                    }
                }
                Json::Object(map) => {
                    for (key, item) in map {
                        node.properties.push((
                            key.encode_utf16().collect(),
                            decode(item, nodes, depth + 1)?,
                        ));
                    }
                }
            }
            if nodes.len() >= 1024 {
                return None;
            }
            nodes.push(node);
            Some(Value::Ref(nodes.len() - 1))
        }
        if s.len() > 4096 {
            return None;
        }
        let mut nodes = Vec::new();
        let root = decode(serde_json::from_str(s).ok()?, &mut nodes, 0)?;
        Some(Self(Arc::new(Graph {
            root,
            nodes,
            charge: s.len() * 2,
        })))
    }
}
