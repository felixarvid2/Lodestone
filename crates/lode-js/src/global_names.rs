//! Global `let`, `const` and `class` names declared by a later script.
//!
//! Boa 0.22 compiles a name that no declaration in scope binds as a lookup on the global object.
//! A function compiled by an earlier script therefore misses a top-level `let`, `const` or
//! `class` that a later script declares: it throws "x is not defined" (or sees `typeof x` as
//! "undefined") where browsers find the binding. A sloppy direct `eval` at the top level marks
//! Boa's global environment as one that can gain bindings, and Boa then checks the realm's
//! declarations at each such lookup, in the global environment and in every environment created
//! from it afterwards.
//!
//! That check slows name lookups from then on (by a fifth to a third in closure-heavy code), so a
//! context turns it on only when a classic script declares a top-level lexical name that earlier
//! code mentioned: the words of every classic script and of every string compiled as code are
//! remembered (as hashes) until then. A declaration in a destructuring pattern counts as one of a
//! mentioned name once anything was compiled before it.
//!
//! Not covered: a function whose own scope chain holds an environment created before the switch
//! (a closure inside an older IIFE, say) keeps the plain lookup, and a top-level declaration made
//! by `eval` or a module script does not turn the check on.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;

use boa_engine::property::{PropertyDescriptor, PropertyKey};
use boa_engine::{Context, JsObject, Source, js_string};

use crate::{Token, scan};

/// Per-context state, kept as context data so the compile hook reaches it too.
#[derive(Default)]
pub(crate) struct GlobalNames {
    /// Hashes of the words compiled so far; emptied once the check is on.
    seen: RefCell<HashSet<u64>>,
    /// Whether the global environment has been switched to the checked lookup.
    done: Cell<bool>,
    /// Set while the switch itself runs, so the compile hook lets its `eval` through.
    switching: Cell<bool>,
}

fn hash(word: &[u8]) -> u64 {
    // FNV-1a: a collision only turns the check on early.
    word.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub(crate) fn install(ctx: &mut Context) {
    ctx.insert_data(GlobalNames::default());
}

/// Whether the switch is running its own `eval` (the compile hook must not police it).
pub(crate) fn switching(ctx: &Context) -> bool {
    ctx.get_data::<GlobalNames>()
        .is_some_and(|g| g.switching.get())
}

/// Remembers the words of a string about to be compiled as code (`eval`, `Function`, event
/// handler attributes).
pub(crate) fn note_code(ctx: &Context, source: &str) {
    let Some(names) = ctx.get_data::<GlobalNames>() else {
        return;
    };
    if names.done.get() {
        return;
    }
    let mut seen = names.seen.borrow_mut();
    scan(source, usize::MAX, usize::MAX, |token, _| {
        if let Token::Word(w) = token {
            seen.insert(hash(w));
        }
    });
}

/// The top-level lexical names `source` declares, and whether it declares one through a
/// destructuring pattern (or another form the scan cannot name).
pub(crate) fn declared(source: &str) -> (Vec<&[u8]>, bool) {
    let mut names = Vec::new();
    let mut unnamed = false;
    // Inside a top-level `let` or `const` statement, until its `;`.
    let mut in_decl = false;
    // The next top-level word is a declared name.
    let mut expect = false;
    scan(source, usize::MAX, usize::MAX, |token, depth| {
        if depth != 0 {
            return;
        }
        match token {
            Token::Word(w) if expect => {
                names.push(w);
                expect = false;
            }
            Token::Word(b"let" | b"const") => {
                in_decl = true;
                expect = true;
            }
            Token::Word(b"class") => expect = true,
            Token::Word(_) => {}
            Token::Punct(b'{' | b'[') if expect => {
                unnamed = true;
                expect = false;
            }
            Token::Punct(b',') if in_decl => expect = true,
            Token::Punct(b';') => {
                in_decl = false;
                expect = false;
            }
            Token::Punct(_) => expect = false,
        }
    });
    (names, unnamed)
}

/// Called before a classic script runs: switches the global environment to the checked lookup
/// when the script declares a top-level lexical name earlier code mentioned, then remembers the
/// script's words.
pub(crate) fn before_script(ctx: &mut Context, source: &str) {
    let Some(names) = ctx.get_data::<GlobalNames>() else {
        return;
    };
    if names.done.get() {
        return;
    }
    let needed = {
        let seen = names.seen.borrow();
        if seen.is_empty() {
            false
        } else {
            let (declared, unnamed) = declared(source);
            unnamed || declared.iter().any(|w| seen.contains(&hash(w)))
        }
    };
    if needed {
        switch(ctx);
        return;
    }
    note_code(ctx, source);
}

/// Runs a sloppy top-level direct `eval`, which marks the global environment. Page code never
/// runs here: the global `eval` must be the built-in one, or a data property that can be
/// swapped for it while the switch runs.
fn switch(ctx: &mut Context) {
    let key = PropertyKey::from(js_string!("eval"));
    let global = ctx.global_object();
    let builtin: JsObject = ctx.intrinsics().objects().eval().into();
    let own = global.borrow().properties().get(&key);
    let restore = match &own {
        Some(d)
            if d.value()
                .and_then(|v| v.as_object())
                .is_some_and(|o| o == builtin) =>
        {
            None
        }
        Some(d) if d.is_data_descriptor() && d.configurable() == Some(true) => Some(own.clone()),
        Some(_) => return,
        None => Some(None),
    };
    if restore.is_some() {
        let swap = PropertyDescriptor::builder()
            .value(builtin)
            .writable(true)
            .enumerable(false)
            .configurable(true);
        if global
            .define_property_or_throw(key.clone(), swap, ctx)
            .is_err()
        {
            return;
        }
    }
    let names = ctx.get_data::<GlobalNames>().expect("installed");
    names.switching.set(true);
    let ran = ctx.eval(Source::from_bytes("eval('')"));
    let names = ctx.get_data::<GlobalNames>().expect("installed");
    names.switching.set(false);
    if ran.is_ok() {
        names.done.set(true);
        names.seen.borrow_mut().clear();
        names.seen.borrow_mut().shrink_to_fit();
    }
    match restore {
        None => {}
        Some(Some(d)) => {
            let _ = global.define_property_or_throw(key, d, ctx);
        }
        Some(None) => {
            let _ = global.delete_property_or_throw(key, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GlobalNames, declared};
    use crate::{JsContext, Limits, Value};

    fn done(c: &JsContext) -> bool {
        c.ctx.get_data::<GlobalNames>().unwrap().done.get()
    }

    #[test]
    fn earlier_functions_see_later_global_declarations() {
        let mut c = JsContext::new(Limits::default());
        c.eval(
            "function g() { try { return typeof later + ':' + later } catch (e) { return 'E' } }
             function bump() { counter++; return counter }",
        )
        .unwrap();
        c.eval("var unrelated = 1").unwrap();
        assert!(!done(&c), "nothing earlier mentions `unrelated`");
        c.eval("const later = 'L'; class K {}").unwrap();
        assert!(done(&c));
        assert_eq!(c.eval("g()").unwrap(), Value::String("string:L".into()));
        // Assignment from earlier code reaches the binding, not a global object property.
        c.eval("let counter = 0").unwrap();
        assert_eq!(c.eval("bump(); bump()").unwrap(), Value::Number(2.0));
        assert_eq!(
            c.eval("counter + ':' + typeof globalThis.counter").unwrap(),
            Value::String("2:undefined".into())
        );
    }

    #[test]
    fn a_replaced_eval_is_not_called_and_comes_back() {
        let mut c = JsContext::new(Limits::default());
        c.eval("var calls = 0; eval = function () { calls++ }; function g() { return x }")
            .unwrap();
        c.eval("const x = 7").unwrap();
        assert!(done(&c));
        assert_eq!(c.eval("g()").unwrap(), Value::Number(7.0));
        assert_eq!(c.eval("eval(''); calls").unwrap(), Value::Number(1.0));
    }

    #[test]
    fn strings_compiled_as_code_count_as_mentions() {
        let mut c = JsContext::new(Limits::default());
        c.eval("var h = new Function('return typeof late')")
            .unwrap();
        c.eval("let late = 1").unwrap();
        assert_eq!(c.eval("h()").unwrap(), Value::String("number".into()));
    }

    fn names(source: &str) -> (Vec<String>, bool) {
        let (names, unnamed) = declared(source);
        let names = names
            .into_iter()
            .map(|w| String::from_utf8_lossy(w).into_owned())
            .collect();
        (names, unnamed)
    }

    #[test]
    fn top_level_lexical_names_are_found() {
        assert_eq!(names("const a = 1;"), (vec!["a".into()], false));
        assert_eq!(
            names("let a = f(x, y), b = [1, 2]; class K {} var v = 1"),
            (vec!["a".into(), "b".into(), "K".into()], false)
        );
        assert_eq!(names("const {a, b} = o;"), (vec![], true));
        // Blocks, loops and function bodies declare nothing at the top level.
        assert_eq!(
            names("{ let a } for (let i = 0;;) {} function f() { const c = 1 }"),
            (vec![], false)
        );
        // Strings, comments and templates are skipped.
        assert_eq!(names("'const a'; // let b\n`${1}`"), (vec![], false));
    }
}
