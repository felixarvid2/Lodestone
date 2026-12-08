//! A minimal `console`: `log`, `info`, `warn`, `error` and `debug`, each handing one message to a
//! host callback.
//!
//! The host installs it with [`JsContext::install_console`] and decides what happens to the
//! messages (`lodestone` queues a `ViewEvent::Console`). Everything else a browser console has
//! (`assert`, `table`, `group`, `time`, `trace`, `dir`, `count`, `clear`) is absent: it is
//! `undefined`, so a script that calls it throws a `TypeError`, as it would on any engine without
//! the member.
//!
//! # Conversion
//!
//! Each argument is converted as JavaScript's `String(value)` does and the results are joined by
//! one space. There are **no format specifiers** (`%s`, `%d`, `%o`, `%c` stay as written, and the
//! arguments after a first string are not consumed by them). A symbol becomes its descriptive
//! string (`Symbol(x)`), as `String(symbol)` does. A conversion that throws (an object whose
//! `toString` throws, for example) is not an error of the `console` call: that argument is shown
//! as the engine's own rendering of the value (which runs no script). Converting an argument can
//! run script (`toString`, `Symbol.toPrimitive`), under the limits of the call that runs it.
//!
//! # Caps
//!
//! A message is cut at [`MAX_MESSAGE_BYTES`] bytes (on a character boundary, with a trailing
//! `...`), and the conversion stops once the cap is reached, so one huge argument is never copied
//! whole. The number of messages is the host's to bound ([`JsContext::install_console`] cannot
//! know what a message costs it); `lodestone` keeps at most 1000 per page.

use std::rc::Rc;

use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsValue, NativeFunction, js_string};

use crate::{JsContext, JsError, convert_error};

/// Longest console message, in bytes of UTF-8 (the cut-off marker `...` included).
pub const MAX_MESSAGE_BYTES: usize = 4096;

/// Which `console` method produced a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ConsoleLevel {
    Log,
    Info,
    Warn,
    Error,
    Debug,
}

/// The host's receiver of console messages.
type Sink = Rc<dyn Fn(ConsoleLevel, String)>;

/// Host data of the context (the context stores `Any`).
struct ConsoleHandle(Sink);

impl std::fmt::Debug for ConsoleHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ConsoleHandle")
    }
}

/// Cuts `s` to at most `max` bytes at a character boundary, adding `...` when it was cut (the
/// result is still at most `max` bytes, for `max >= 3`).
pub fn truncate_message(s: &mut String, max: usize) {
    if s.len() <= max {
        return;
    }
    let mut cut = max.saturating_sub(3);
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    s.push_str("...");
}

fn call(level: ConsoleLevel, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let Some(sink) = ctx.get_data::<ConsoleHandle>().map(|h| h.0.clone()) else {
        return Ok(JsValue::undefined());
    };
    let mut message = String::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            message.push(' ');
        }
        let text = match arg.as_symbol() {
            Some(sym) => sym.descriptive_string().to_std_string_escaped(),
            None => match arg.to_string(ctx) {
                Ok(s) => s.to_std_string_escaped(),
                Err(_) => arg.display().to_string(),
            },
        };
        message.push_str(&text);
        if message.len() > MAX_MESSAGE_BYTES {
            break;
        }
    }
    truncate_message(&mut message, MAX_MESSAGE_BYTES);
    sink(level, message);
    Ok(JsValue::undefined())
}

impl JsContext {
    /// Defines the global `console` (see the [module](self)); every call delivers one message to
    /// `sink`, on the thread that runs the script, while the script is running. The sink must not
    /// call back into this context. Errors if the realm refuses the definition (not expected).
    pub fn install_console(
        &mut self,
        sink: Rc<dyn Fn(ConsoleLevel, String)>,
    ) -> Result<(), JsError> {
        let ctx = &mut self.ctx;
        ctx.insert_data(ConsoleHandle(sink));
        type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;
        let methods: [(_, Native); 5] = [
            (js_string!("log"), |_, a, c| call(ConsoleLevel::Log, a, c)),
            (js_string!("info"), |_, a, c| call(ConsoleLevel::Info, a, c)),
            (js_string!("warn"), |_, a, c| call(ConsoleLevel::Warn, a, c)),
            (js_string!("error"), |_, a, c| {
                call(ConsoleLevel::Error, a, c)
            }),
            (js_string!("debug"), |_, a, c| {
                call(ConsoleLevel::Debug, a, c)
            }),
        ];
        let mut init = ObjectInitializer::new(ctx);
        for (name, f) in methods {
            init.function(NativeFunction::from_fn_ptr(f), name, 0);
        }
        let console = init.build();
        ctx.register_global_property(js_string!("console"), console, Attribute::all())
            .map_err(convert_error)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::Limits;

    type Log = Rc<RefCell<Vec<(ConsoleLevel, String)>>>;

    fn with_console() -> (JsContext, Log) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut js = JsContext::new(Limits::default());
        let sink = log.clone();
        js.install_console(Rc::new(move |l, m| sink.borrow_mut().push((l, m))))
            .unwrap();
        (js, log)
    }

    #[test]
    fn levels_and_joining() {
        let (mut js, log) = with_console();
        js.eval("console.log('a', 1, true, null, undefined, [1,2], {}); console.info('i'); console.warn('w'); console.error('e'); console.debug('d');")
            .unwrap();
        let got = log.borrow().clone();
        assert_eq!(
            got,
            [
                (
                    ConsoleLevel::Log,
                    "a 1 true null undefined 1,2 [object Object]".to_string()
                ),
                (ConsoleLevel::Info, "i".to_string()),
                (ConsoleLevel::Warn, "w".to_string()),
                (ConsoleLevel::Error, "e".to_string()),
                (ConsoleLevel::Debug, "d".to_string()),
            ]
        );
    }

    #[test]
    fn no_format_specifiers() {
        let (mut js, log) = with_console();
        js.eval("console.log('%s is %d', 'x', 5); console.log('%c', 'color:red'); console.log()")
            .unwrap();
        let got: Vec<String> = log.borrow().iter().map(|(_, m)| m.clone()).collect();
        assert_eq!(got, ["%s is %d x 5", "%c color:red", ""]);
    }

    #[test]
    fn symbols_and_throwing_conversions_do_not_throw() {
        let (mut js, log) = with_console();
        js.eval(
            "console.log(Symbol('s')); \
             console.log({ toString() { throw new Error('no'); } }); \
             console.log(Object.create(null)); \
             console.log(1n, -0, NaN)",
        )
        .unwrap();
        let got: Vec<String> = log.borrow().iter().map(|(_, m)| m.clone()).collect();
        assert_eq!(got[0], "Symbol(s)");
        assert!(!got[1].is_empty());
        assert!(!got[2].is_empty());
        assert_eq!(got[3], "1 0 NaN");
    }

    #[test]
    fn long_messages_are_cut_on_a_character_boundary() {
        let (mut js, log) = with_console();
        js.eval("console.log('é'.repeat(100000)); console.log('a'.repeat(5000), 'b')")
            .unwrap();
        let got = log.borrow().clone();
        for (_, m) in &got {
            assert!(m.len() <= MAX_MESSAGE_BYTES, "{}", m.len());
            assert!(m.ends_with("..."));
        }
        assert!(got[1].1.starts_with("aaa"));
    }

    #[test]
    fn many_arguments_stop_at_the_cap() {
        let (mut js, log) = with_console();
        js.eval("console.log(...Array(2000).fill('x'.repeat(100)))")
            .unwrap();
        let m = log.borrow()[0].1.clone();
        assert!(m.len() <= MAX_MESSAGE_BYTES);
    }

    #[test]
    fn truncate_is_exact_at_the_boundary() {
        let mut s = "a".repeat(MAX_MESSAGE_BYTES);
        truncate_message(&mut s, MAX_MESSAGE_BYTES);
        assert_eq!(s.len(), MAX_MESSAGE_BYTES);
        assert!(!s.ends_with("..."));
        let mut s = "a".repeat(MAX_MESSAGE_BYTES + 1);
        truncate_message(&mut s, MAX_MESSAGE_BYTES);
        assert_eq!(s.len(), MAX_MESSAGE_BYTES);
        assert!(s.ends_with("..."));
        // A multi-byte character that straddles the cut is dropped whole.
        let mut s = format!("{}é", "a".repeat(MAX_MESSAGE_BYTES - 4));
        s.push_str("tail");
        truncate_message(&mut s, MAX_MESSAGE_BYTES);
        assert!(s.len() <= MAX_MESSAGE_BYTES);
        assert!(s.ends_with("..."));
    }

    #[test]
    fn other_console_members_do_not_exist() {
        let (mut js, _) = with_console();
        assert_eq!(
            js.eval("typeof console.table + typeof console.assert + typeof console.group")
                .unwrap(),
            crate::Value::String("undefinedundefinedundefined".into())
        );
    }

    #[test]
    fn without_install_there_is_no_console() {
        let mut js = JsContext::new(Limits::default());
        assert_eq!(
            js.eval("typeof console").unwrap(),
            crate::Value::String("undefined".into())
        );
    }
}
