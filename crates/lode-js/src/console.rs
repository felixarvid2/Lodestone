//! Console Standard logging, formatting, counting, timing and grouping.
//! The sink is text-only. CSS directives consume an argument, and object
//! previews show only shallow data properties without invoking getters.
//! Lodestone separately bounds the number of messages per page.

use crate::{JsCtx, JsError, convert_error};
use boa_engine::{
    Context, JsResult, JsString, JsValue, NativeFunction, js_string,
    object::ObjectInitializer,
    property::{Attribute, PropertyDescriptor, PropertyKey},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Instant,
};

const MAX_LABELS: usize = 128;
const MAX_GROUPS: usize = 32;
const MAX_PREVIEW: usize = 16;
const MAX_TABLE_ROWS: usize = 32;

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

/// Hands the host a message that is not from this context's own `console`: a worker's.
pub(crate) fn relay(ctx: &Context, level: ConsoleLevel, text: String) {
    if let Some(console) = ctx.get_data::<Console>() {
        let sink = console.sink.clone();
        sink(level, text)
    }
}

struct Console {
    sink: Sink,
    groups: Cell<usize>,
    counters: RefCell<HashMap<String, u64>>,
    timers: RefCell<HashMap<String, Instant>>,
}

impl Console {
    fn emit(&self, level: ConsoleLevel, text: &str) {
        let mut message = "  ".repeat(self.groups.get());
        message.push_str(text);
        truncate_message(&mut message, MAX_MESSAGE_BYTES);
        (self.sink)(level, message);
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

// Leave one extra code unit to detect truncation at an exact boundary.
fn bounded(s: &JsString) -> String {
    s.get_expect(..s.len().min(MAX_MESSAGE_BYTES + 1))
        .to_std_string_escaped()
}

fn string(arg: &JsValue, ctx: &mut Context) -> JsResult<String> {
    if let Some(symbol) = arg.as_symbol() {
        let label = symbol
            .description()
            .map_or_else(String::new, |s| bounded(&s));
        return Ok(format!("Symbol({label})"));
    }
    match arg.to_string(ctx) {
        Ok(s) => Ok(bounded(&s)),
        Err(e) if e.as_engine().is_some() => Err(e),
        Err(_) => Ok("[unprintable]".into()),
    }
}

/// What the console shows for `arg` where no format asks for something else: an error with where it
/// was made, a plain object or an array with what is in it.
fn shown(arg: &JsValue, ctx: &mut Context) -> JsResult<String> {
    let Some(o) = arg.as_object() else {
        return string(arg, ctx);
    };
    if let Some(text) = ctx.error_text(arg) {
        return Ok(text.to_string());
    }
    if o.is_ordinary() || o.is_array() {
        return preview(arg, ctx);
    }
    string(arg, ctx)
}

fn preview(arg: &JsValue, ctx: &mut Context) -> JsResult<String> {
    let Some(o) = arg.as_object() else {
        return string(arg, ctx);
    };
    if !o.is_ordinary() && !o.is_array() {
        return Ok("[object]".into());
    }
    let array = o.is_array();
    let mut result = String::from(if array { "[" } else { "{" });
    // Limit indexed objects before enumerating all their keys.
    let mut keys = o.element_indices(MAX_PREVIEW + 1, ctx)?;
    if keys.len() <= MAX_PREVIEW {
        keys = o.own_property_keys(ctx)?;
    }
    let mut count = 0;
    for key in keys {
        if matches!(key, PropertyKey::Symbol(_)) {
            continue;
        }
        let Some(desc) = o.get_own_property(key.clone(), ctx)? else {
            continue;
        };
        if desc.enumerable() != Some(true) {
            continue;
        }
        if count > 0 {
            result.push_str(", ")
        }
        if count == MAX_PREVIEW {
            result.push_str("...");
            break;
        }
        if !array {
            match key {
                PropertyKey::String(name) => result.push_str(&bounded(&name)),
                _ => result.push_str(&key.to_string()),
            }
            result.push_str(": ");
        }
        match desc.value() {
            None => result.push_str("[Getter]"),
            Some(v) if v.is_object() => result.push_str("[object]"),
            Some(v) if v.is_string() => result.push_str(&format!("{:?}", string(v, ctx)?)),
            Some(v) => result.push_str(&string(v, ctx)?),
        }
        count += 1;
        if result.len() > MAX_MESSAGE_BYTES {
            break;
        }
    }
    result.push(if array { ']' } else { '}' });
    Ok(result)
}

fn number(arg: &JsValue, float: bool, ctx: &mut Context) -> JsResult<String> {
    if arg.is_symbol() {
        return Ok("NaN".into());
    }
    let s = string(arg, ctx)?;
    let v = JsValue::from(JsString::from(s));
    let n = if float {
        ctx.intrinsics()
            .objects()
            .parse_float()
            .call(&JsValue::undefined(), &[v], ctx)?
    } else {
        ctx.intrinsics()
            .objects()
            .parse_int()
            .call(&JsValue::undefined(), &[v, 10.into()], ctx)?
    };
    string(&n, ctx)
}

fn format_args(args: &[JsValue], ctx: &mut Context) -> JsResult<String> {
    let mut out = String::new();
    let mut i = 0;
    if args.len() > 1
        && let Some(s) = args[0].as_string()
    {
        let fmt = bounded(&s);
        let mut chars = fmt.chars().peekable();
        i = 1;
        while let Some(c) = chars.next() {
            if out.len() > MAX_MESSAGE_BYTES {
                break;
            }
            if c != '%' {
                out.push(c);
                continue;
            }
            if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%');
                continue;
            }
            let Some(v) = args.get(i) else {
                out.push('%');
                continue;
            };
            match chars.peek() {
                Some('s') => out.push_str(&string(v, ctx)?),
                Some('d' | 'i') => out.push_str(&number(v, false, ctx)?),
                Some('f') => out.push_str(&number(v, true, ctx)?),
                Some('o' | 'O') => out.push_str(&preview(v, ctx)?),
                Some('c') => {}
                _ => {
                    out.push('%');
                    continue;
                }
            }
            chars.next();
            i += 1;
        }
    }
    for (n, v) in args[i..].iter().enumerate() {
        if out.len() >= MAX_MESSAGE_BYTES {
            out.push(' ');
            break;
        }
        if n > 0 || i > 0 {
            out.push(' ')
        }
        out.push_str(&shown(v, ctx)?);
    }
    truncate_message(&mut out, MAX_MESSAGE_BYTES);
    Ok(out)
}

fn call(level: ConsoleLevel, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let message = format_args(args, ctx)?;
    if let Some(c) = ctx.get_data::<Console>() {
        c.emit(level, &message)
    }
    Ok(JsValue::undefined())
}

fn labelled(op: &str, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let label = match args.first() {
        Some(v) if !v.is_undefined() => string(v, ctx)?,
        _ => "default".into(),
    };
    let Some(c) = ctx.get_data::<Console>() else {
        return Ok(JsValue::undefined());
    };
    let warn = |s: &str| c.emit(ConsoleLevel::Warn, s);
    if label.len() > MAX_MESSAGE_BYTES {
        warn("Console label too long");
        return Ok(JsValue::undefined());
    }
    match op {
        "count" => {
            let mut counters = c.counters.borrow_mut();
            if counters.len() >= MAX_LABELS && !counters.contains_key(&label) {
                warn("Too many counters")
            } else {
                let count = counters.entry(label.clone()).or_default();
                *count = count.saturating_add(1);
                c.emit(ConsoleLevel::Log, &format!("{label}: {count}"));
            }
        }
        "countReset" => {
            if c.counters.borrow_mut().remove(&label).is_none() {
                warn(&format!("No counter named {label}"));
            }
        }
        "time" => {
            let mut timers = c.timers.borrow_mut();
            if timers.contains_key(&label) {
                warn(&format!("Timer {label} already exists"))
            } else if timers.len() >= MAX_LABELS {
                warn("Too many timers")
            } else {
                timers.insert(label, Instant::now());
            }
        }
        "timeLog" => {
            let elapsed = c.timers.borrow().get(&label).map(Instant::elapsed);
            let Some(elapsed) = elapsed else {
                warn(&format!("No timer named {label}"));
                return Ok(JsValue::undefined());
            };
            let mut text = format!("{label}: {:.3} ms", elapsed.as_secs_f64() * 1000.0);
            if args.len() > 1 {
                text.push(' ');
                text.push_str(&format_args(&args[1..], ctx)?);
            }
            // Formatting ran the page's code: the borrow of the console ended before it.
            if let Some(c) = ctx.get_data::<Console>() {
                c.emit(ConsoleLevel::Log, &text)
            }
        }
        "timeEnd" => {
            if let Some(start) = c.timers.borrow_mut().remove(&label) {
                c.emit(
                    ConsoleLevel::Log,
                    &format!("{label}: {:.3} ms", start.elapsed().as_secs_f64() * 1000.0),
                );
            } else {
                warn(&format!("No timer named {label}"))
            }
        }
        _ => unreachable!(),
    }
    Ok(JsValue::undefined())
}

fn assertion(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if !args.first().is_some_and(JsValue::to_boolean) {
        let mut text = "Assertion failed".to_owned();
        if args.len() > 1 {
            text.push_str(": ");
            text.push_str(&format_args(&args[1..], ctx)?)
        }
        if let Some(c) = ctx.get_data::<Console>() {
            c.emit(ConsoleLevel::Error, &text)
        }
    }
    Ok(JsValue::undefined())
}

/// `console.table(data)`: a line for each row. Data without rows is logged as it is.
fn table(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let args = &args[..args.len().min(1)];
    let Some(data) = args.first().and_then(JsValue::as_object) else {
        return call(ConsoleLevel::Log, args, ctx);
    };
    if !data.is_ordinary() && !data.is_array() {
        return call(ConsoleLevel::Log, args, ctx);
    }
    let mut rows = data.element_indices(MAX_TABLE_ROWS + 1, ctx)?;
    if rows.len() <= MAX_TABLE_ROWS {
        rows = data.own_property_keys(ctx)?;
    }
    let mut text = String::new();
    let mut count = 0;
    for key in rows {
        let name = match &key {
            PropertyKey::Symbol(_) => continue,
            PropertyKey::String(name) => bounded(name),
            _ => key.to_string(),
        };
        let Some(desc) = data.get_own_property(key, ctx)? else {
            continue;
        };
        let (Some(true), Some(value)) = (desc.enumerable(), desc.value()) else {
            continue;
        };
        if count > 0 {
            text.push('\n');
        }
        if count == MAX_TABLE_ROWS || text.len() > MAX_MESSAGE_BYTES {
            text.push_str("...");
            break;
        }
        text.push_str(&format!("{name}: {}", preview(value, ctx)?));
        count += 1;
    }
    if count == 0 {
        return call(ConsoleLevel::Log, args, ctx);
    }
    if let Some(c) = ctx.get_data::<Console>() {
        c.emit(ConsoleLevel::Log, &text)
    }
    Ok(JsValue::undefined())
}

/// `console.dir(item)`: what is in the object. The options say how a browser's tools show it.
fn dir(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let text = match args.first() {
        Some(item) => preview(item, ctx)?,
        None => "undefined".into(),
    };
    if let Some(c) = ctx.get_data::<Console>() {
        c.emit(ConsoleLevel::Log, &text)
    }
    Ok(JsValue::undefined())
}

/// `console.trace(...data)`: the data under the label `Trace`.
fn trace(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut text = "Trace".to_owned();
    if !args.is_empty() {
        text.push_str(": ");
        text.push_str(&format_args(args, ctx)?);
    }
    if let Some(c) = ctx.get_data::<Console>() {
        c.emit(ConsoleLevel::Log, &text)
    }
    Ok(JsValue::undefined())
}

/// `console.clear()`: empties the group stack. The host keeps what it was given.
fn clear(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(c) = ctx.get_data::<Console>() {
        c.groups.set(0);
    }
    Ok(JsValue::undefined())
}

fn group(_: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if !args.is_empty() {
        call(ConsoleLevel::Log, args, ctx)?;
    }
    if let Some(c) = ctx.get_data::<Console>() {
        c.groups.set((c.groups.get() + 1).min(MAX_GROUPS));
    }
    Ok(JsValue::undefined())
}

fn group_end(_: &JsValue, _: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(c) = ctx.get_data::<Console>() {
        c.groups.set(c.groups.get().saturating_sub(1));
    }
    Ok(JsValue::undefined())
}

impl JsCtx<'_> {
    /// Defines the global `console` (see the [module](self)); messages are delivered to
    /// `sink`, on the thread that runs the script, while the script is running. The sink must not
    /// call back into this context. Errors if the realm refuses the definition (not expected).
    pub fn install_console(
        &mut self,
        sink: Rc<dyn Fn(ConsoleLevel, String)>,
    ) -> Result<(), JsError> {
        let ctx = &mut self.ctx;
        ctx.insert_data(Console {
            sink,
            groups: Cell::default(),
            counters: RefCell::default(),
            timers: RefCell::default(),
        });
        type Native = fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue>;
        let methods: [(_, Native); 19] = [
            (js_string!("assert"), assertion),
            (js_string!("clear"), clear),
            (js_string!("dir"), dir),
            (js_string!("dirxml"), |_, a, c| {
                call(ConsoleLevel::Log, a, c)
            }),
            (js_string!("table"), table),
            (js_string!("trace"), trace),
            (js_string!("timeLog"), |_, a, c| labelled("timeLog", a, c)),
            (js_string!("count"), |_, a, c| labelled("count", a, c)),
            (js_string!("countReset"), |_, a, c| {
                labelled("countReset", a, c)
            }),
            (js_string!("time"), |_, a, c| labelled("time", a, c)),
            (js_string!("timeEnd"), |_, a, c| labelled("timeEnd", a, c)),
            (js_string!("group"), group),
            (js_string!("groupCollapsed"), group),
            (js_string!("groupEnd"), group_end),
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
        for key in console.own_property_keys(ctx).map_err(convert_error)? {
            let shown = PropertyDescriptor::builder().enumerable(true);
            console
                .define_property_or_throw(key, shown, ctx)
                .map_err(convert_error)?;
        }
        ctx.register_global_property(js_string!("console"), console, Attribute::all())
            .map_err(convert_error)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::JsContext;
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
                    "a 1 true null undefined [1, 2] {}".to_string()
                ),
                (ConsoleLevel::Info, "i".to_string()),
                (ConsoleLevel::Warn, "w".to_string()),
                (ConsoleLevel::Error, "e".to_string()),
                (ConsoleLevel::Debug, "d".to_string()),
            ]
        );
    }

    #[test]
    fn errors_are_shown_with_where_they_were_made_and_objects_with_what_is_in_them() {
        let (mut js, log) = with_console();
        js.eval(
            "function f() { return new TypeError('no'); }
             console.error(f());
             console.error('failed:', f());
             console.log({ a: 1, b: 'x', c: {}, get d() { throw 1; } });
             console.log(new Map());",
        )
        .unwrap();
        let got: Vec<String> = log.borrow().iter().map(|(_, m)| m.clone()).collect();
        assert!(
            got[0].starts_with("TypeError: no\n    at f ("),
            "{}",
            got[0]
        );
        assert!(got[1].starts_with("failed: TypeError: no\n    at f ("));
        assert_eq!(got[2], "{a: 1, b: \"x\", c: [object], d: [Getter]}");
        assert_eq!(got[3], "[object Map]");
    }

    #[test]
    fn text_and_css_formats() {
        let (mut js, log) = with_console();
        js.eval("console.log('%s is %d', 'x', 5); console.log('%c', 'color:red'); console.log()")
            .unwrap();
        let got: Vec<String> = log.borrow().iter().map(|(_, m)| m.clone()).collect();
        assert_eq!(got, ["x is 5", "", ""]);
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
    fn optional_console_members() {
        let (mut js, _) = with_console();
        assert_eq!(
            js.eval("typeof console.profile + typeof console.table + typeof console.group")
                .unwrap(),
            crate::Value::String("undefinedfunctionfunction".into())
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

    #[test]
    fn formatting_is_shallow_and_preserves_unmatched_tokens() {
        let (mut js, log) = with_console();
        js.eval(
            r#"
            let hits=0, obj={x:7, get y(){hits++;return 8}};obj.self=obj;
            console.log('%s %d %i %f %o %c%% %q %s','x',3.9,'-4px','1.25x',obj,'color:red');
            console.info('%O', [true,'ok'], hits);
            console.warn('%d %i',Symbol(),null);
        "#,
        )
        .unwrap();
        let got = log.borrow();
        assert_eq!(
            got[0].1,
            "x 3 -4 1.25 {x: 7, y: [Getter], self: [object]} % %q %s"
        );
        assert_eq!(got[1].1, r#"[true, "ok"] 0"#);
        assert_eq!(got[2].1, "NaN NaN");
    }

    #[test]
    fn groups_assert_labels_and_timers() {
        let (mut js, log) = with_console();
        js.eval(r#"
            console.groupEnd(); console.group('A %d',3);
            console.count(); console.count(); console.countReset(); console.count();
            console.groupCollapsed('B'); console.assert(true,'hidden'); console.assert(false,'got %s','no');
            console.groupEnd(); console.groupEnd();
            console.time('cost'); console.timeEnd('cost'); console.timeEnd('cost');
        "#).unwrap();
        let got = log.borrow();
        assert_eq!(got.len(), 8);
        assert_eq!(got[0].1, "A 3");
        assert_eq!(got[1].1, "  default: 1");
        assert_eq!(got[2].1, "  default: 2");
        assert_eq!(got[3].1, "  default: 1");
        assert_eq!(got[4].1, "  B");
        assert_eq!(
            got[5],
            (ConsoleLevel::Error, "    Assertion failed: got no".into())
        );
        assert!(got[6].1.starts_with("cost: ") && got[6].1.ends_with(" ms"));
        assert_eq!(got[7].0, ConsoleLevel::Warn);
    }

    #[test]
    fn tables_objects_traces_and_running_timers_are_logged() {
        let (mut js, log) = with_console();
        js.eval(
            r#"
            console.group('g'); console.clear();
            console.table([{a:1},{a:2}]); console.table({x:1}); console.table([]); console.table('t');
            console.dir({a:1},{depth:0}); console.dirxml('d',1); console.trace(); console.trace('at %s','x');
            console.time('t'); console.timeLog('t','on %d',2); console.timeLog('none');
            console.timeLog('t',{toString(){console.timeEnd('t');return 'x'}});
        "#,
        )
        .unwrap();
        let got: Vec<_> = log.borrow().iter().map(|(_, m)| m.clone()).collect();
        assert_eq!(
            got[..9],
            [
                "g",
                "0: {a: 1}\n1: {a: 2}",
                "x: 1",
                "[]",
                "t",
                "{a: 1}",
                "d 1",
                "Trace",
                "Trace: at x"
            ]
        );
        assert!(got[9].starts_with("t: ") && got[9].ends_with(" ms on 2"));
        assert_eq!(got[10], "No timer named none");
    }

    #[test]
    fn caps_include_groups_and_preview_and_stop_further_conversions() {
        let (mut js, log) = with_console();
        js.eval(
            r#"
            for(let i=0;i<140;i++){console.time(i);console.count(i);console.group()}
            let hits=0;
            console.log('%o %s', {x:'å'.repeat(10000)}, {toString(){hits++;return ''}});
            console.log(hits);
        "#,
        )
        .unwrap();
        let got = log.borrow();
        assert!(got.iter().all(|(_, m)| m.len() <= MAX_MESSAGE_BYTES));
        assert!(
            got.iter()
                .any(|(l, m)| *l == ConsoleLevel::Warn && m.contains("Too many timers"))
        );
        assert!(got[got.len() - 2].1.ends_with("..."));
        assert_eq!(got.last().unwrap().1.trim(), "0");
    }
}
