//! The transfer list of `postMessage` and `structuredClone`. The message is copied first; only
//! then do the transferred objects lose what they hold, all or none of them.
use super::{
    errors::exception,
    navigation::state::{movable, moved},
};
use boa_engine::{
    Context, JsObject, JsResult, JsValue,
    object::builtins::{JsArray, JsArrayBuffer},
};

/// Transferred objects of one message.
const MAX_OBJECTS: u64 = 16;

#[derive(Default)]
pub(super) struct Transferables {
    buffers: Vec<JsArrayBuffer>,
    /// `ImageBitmap` and `OffscreenCanvas` objects.
    pub canvases: Vec<JsObject>,
    /// Everything else in the list, in its order: ports, for the callers that know them.
    pub others: Vec<JsObject>,
}

impl Transferables {
    /// Reads `list` (`undefined` and `null` are empty lists). Refuses a buffer that is detached
    /// or listed twice.
    pub fn read(list: &JsValue, proto: &JsObject, ctx: &mut Context) -> JsResult<Self> {
        let mut found = Self::default();
        if list.is_null_or_undefined() {
            return Ok(found);
        }
        let bad = || {
            exception(
                proto,
                "DataCloneError",
                "Invalid or detached object in the transfer list",
            )
        };
        let list = JsArray::from_object(list.as_object().ok_or_else(bad)?).map_err(|_| bad())?;
        let length = list.length(ctx)?;
        if length > MAX_OBJECTS {
            return Err(exception(
                proto,
                "QuotaExceededError",
                "Too many transferred objects",
            ));
        }
        for i in 0..length {
            let object = list.get(i as u32, ctx)?.as_object().ok_or_else(bad)?;
            let Ok(buffer) = JsArrayBuffer::from_object(object.clone()) else {
                if !movable(&object, ctx)? {
                    found.others.push(object);
                } else if found.canvases.iter().any(|c| JsObject::equals(c, &object)) {
                    return Err(bad());
                } else {
                    found.canvases.push(object);
                }
                continue;
            };
            let twice = found
                .buffers
                .iter()
                .any(|b| JsObject::equals(&b.clone().into(), &object));
            if twice || buffer.is_detached(ctx) {
                return Err(bad());
            }
            found.buffers.push(buffer);
        }
        Ok(found)
    }

    /// Like [`Self::read`] for a receiver that takes no ports.
    pub fn read_buffers(list: &JsValue, proto: &JsObject, ctx: &mut Context) -> JsResult<Self> {
        let found = Self::read(list, proto, ctx)?;
        if !found.others.is_empty() {
            return Err(exception(
                proto,
                "DataCloneError",
                "Unsupported object in the transfer list",
            ));
        }
        Ok(found)
    }

    /// Fails when copying the message (which can run getters) detached one of the buffers.
    pub fn check(&self, proto: &JsObject, ctx: &mut Context) -> JsResult<()> {
        if self.buffers.iter().any(|b| b.is_detached(ctx)) {
            return Err(exception(
                proto,
                "DataCloneError",
                "A transferred buffer is detached",
            ));
        }
        for canvas in &self.canvases {
            movable(canvas, ctx)?;
        }
        Ok(())
    }

    /// Takes the bytes from the sender's buffers, after [`Self::check`].
    pub fn detach(self, ctx: &mut Context) -> JsResult<()> {
        for buffer in self.buffers {
            buffer.detach(ctx)?;
        }
        for canvas in &self.canvases {
            moved(canvas, ctx)?;
        }
        Ok(())
    }
}
