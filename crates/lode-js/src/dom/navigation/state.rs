//! Bounded copies of plain script data. Store a graph of indices, with no
//! references to objects from a page that may have been unloaded.

use std::{collections::HashMap, rc::Rc};

use boa_engine::{
    Context, JsObject, JsResult, JsString, JsValue, js_string, object::builtins::JsArray,
    property::PropertyKey,
};

use super::super::errors::exception;

pub const MAX_STATE_BYTES: usize = 64 * 1024;
const MAX_ITEMS: usize = 2048;

#[derive(Clone, Debug)]
pub struct HistoryState(Rc<Graph>);

#[derive(Debug)]
struct Graph {
    root: Value,
    nodes: Vec<Node>,
}

#[derive(Debug)]
struct Node {
    length: Option<u32>,
    properties: Vec<(Vec<u16>, Value)>,
}

#[derive(Debug)]
enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    Text(Vec<u16>),
    Ref(usize),
}

struct Writer<'a> {
    proto: &'a JsObject,
    left: usize,
    ids: HashMap<JsObject, usize>,
    todo: Vec<JsObject>,
    items: usize,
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
        if let Some(o) = v.as_object()
            && (o.is_array() || o.is_ordinary())
        {
            let id = *self.ids.entry(o.clone()).or_insert_with(|| {
                self.todo.push(o);
                self.todo.len() - 1
            });
            return Ok(Value::Ref(id));
        }
        Err(exception(
            self.proto,
            "DataCloneError",
            "only plain data can be copied",
        ))
    }

    fn node(&mut self, o: &JsObject, ctx: &mut Context) -> JsResult<Node> {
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
        if o.borrow()
            .properties()
            .index_property_keys()
            .nth(MAX_ITEMS - self.items)
            .is_some()
        {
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
            let Some(descriptor) = o.borrow().properties().get(&key) else {
                continue;
            };
            if descriptor.enumerable() != Some(true) {
                continue;
            }
            let v = descriptor.value().ok_or_else(|| {
                exception(self.proto, "DataCloneError", "accessors are not plain data")
            })?;
            let k = match key {
                PropertyKey::String(s) => self.text(&s)?,
                _ => self.text(&JsString::from(key.to_string()))?,
            };
            properties.push((k, self.value(v)?));
        }
        Ok(Node { length, properties })
    }
}

impl HistoryState {
    pub(in crate::dom) fn copy(
        value: &JsValue,
        proto: &JsObject,
        ctx: &mut Context,
    ) -> JsResult<Self> {
        let mut writer = Writer {
            proto,
            left: MAX_STATE_BYTES,
            ids: HashMap::new(),
            todo: vec![],
            items: 0,
        };
        let root = writer.value(value)?;
        let mut nodes = Vec::new();
        while let Some(obj) = writer.todo.get(nodes.len()).cloned() {
            nodes.push(writer.node(&obj, ctx)?);
        }
        Ok(Self(Rc::new(Graph { root, nodes })))
    }
    /// Whether `self` and `other` are the same copy.
    pub(in crate::dom) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    pub(in crate::dom) fn read(&self, ctx: &mut Context) -> JsResult<JsValue> {
        let mut objects = Vec::with_capacity(self.0.nodes.len());
        for node in &self.0.nodes {
            let o = if let Some(len) = node.length {
                let array = JsArray::new(ctx)?;
                array.set(js_string!("length"), len, true, ctx)?;
                JsObject::from(array)
            } else {
                JsObject::with_object_proto(ctx.intrinsics())
            };
            objects.push(o);
        }
        let decode = |v: &Value| -> JsValue {
            match v {
                Value::Null => JsValue::null(),
                Value::Undefined => JsValue::undefined(),
                Value::Bool(b) => (*b).into(),
                Value::Number(n) => (*n).into(),
                Value::Text(s) => JsString::from(s.as_slice()).into(),
                Value::Ref(idx) => objects[*idx].clone().into(),
            }
        };
        for (o, node) in objects.iter().zip(&self.0.nodes) {
            for (key, value) in &node.properties {
                o.create_data_property_or_throw(
                    JsString::from(key.as_slice()),
                    decode(value),
                    ctx,
                )?;
            }
        }
        Ok(decode(&self.0.root))
    }
}
