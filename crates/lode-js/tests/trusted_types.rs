//! Trusted Types enforcement at the sinks (`dom::trusted`), with a policy standing in for the
//! host's CSP core (`lodestone` hands `lode_net::Csp` to the same trait).

use std::{cell::RefCell, rc::Rc, sync::Arc};

use lode_js::{
    JsContext, Limits, Value,
    dom::{TrustedTypesPolicy, TrustedTypesReport},
};

/// `require-trusted-types-for 'script'` (enforced or report-only) and an optional
/// `trusted-types` name list.
struct Policy {
    require: Option<bool>,
    names: Option<(Vec<&'static str>, bool)>,
    sample: bool,
}

impl Policy {
    fn report(&self, report_only: bool) -> TrustedTypesReport {
        TrustedTypesReport {
            original: Arc::from("test policy"),
            report_sample: self.sample,
            report_only,
        }
    }
}

impl TrustedTypesPolicy for Policy {
    fn sink_violations(&self) -> Vec<TrustedTypesReport> {
        self.require.map(|r| self.report(r)).into_iter().collect()
    }
    fn creation_violations(&self, name: &str, created: bool) -> Vec<TrustedTypesReport> {
        match &self.names {
            Some((names, dup)) if !names.contains(&name) || (created && !dup) => {
                vec![self.report(self.require.unwrap_or(false))]
            }
            _ => vec![],
        }
    }
}

fn page(policy: Option<Policy>, run: impl FnOnce(&mut JsContext) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let doc = lode_html::parse("<main id=m></main><p id=o></p><script id=s></script>");
            let doc = Rc::new(RefCell::new(doc));
            let mut c = JsContext::new(Limits {
                recursion_limit: 256,
                ..Limits::default()
            });
            c.attach_document(doc.clone()).unwrap();
            c.set_eval_allowed(true);
            c.set_trusted_types(policy.map(|p| Rc::new(p) as Rc<dyn TrustedTypesPolicy>));
            c.eval(
                "var m = document.getElementById('m'), s = document.getElementById('s'); \
                 function err(f) { try { f(); } catch (e) { return e.name; } return 'none'; }",
            )
            .unwrap();
            run(&mut c);
            drop(doc);
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.to_string())), "{src}");
}

fn enforced() -> Option<Policy> {
    Some(Policy {
        require: Some(false),
        names: None,
        sample: false,
    })
}

const POLICY: &str = "var p = trustedTypes.createPolicy('p', {createHTML: s => s, \
    createScript: s => s, createScriptURL: s => s});";

#[test]
fn without_a_requirement_strings_and_trusted_values_both_work() {
    page(None, |c| {
        c.eval(POLICY).unwrap();
        is(c, "m.innerHTML = '<b>x</b>'; m.innerHTML", "<b>x</b>");
        is(
            c,
            "m.innerHTML = p.createHTML('<i>y</i>'); m.innerHTML",
            "<i>y</i>",
        );
        is(c, "s.text = 'var a = 1'; s.textContent", "var a = 1");
        is(c, "String(Function('return 4')())", "4");
        // A trusted value is read through its brand, not through a replaceable toString.
        is(
            c,
            "var h = p.createHTML('<u>z</u>'); TrustedHTML.prototype.toString = () => 'no'; \
             m.innerHTML = h; m.innerHTML",
            "<u>z</u>",
        );
    });
}

#[test]
fn every_sink_refuses_a_string_and_accepts_its_trusted_type() {
    page(enforced(), |c| {
        c.eval(POLICY).unwrap();
        let cases = [
            ("m.innerHTML = X", "p.createHTML('<b>1</b>')"),
            (
                "document.getElementById('o').outerHTML = X",
                "p.createHTML('<p>2</p>')",
            ),
            (
                "m.insertAdjacentHTML('beforeend', X)",
                "p.createHTML('<i>3</i>')",
            ),
            ("m.setHTMLUnsafe(X)", "p.createHTML('<s>4</s>')"),
            (
                "new DOMParser().parseFromString(X, 'text/html')",
                "p.createHTML('<a>5</a>')",
            ),
            ("Document.parseHTMLUnsafe(X)", "p.createHTML('<a>6</a>')"),
            ("s.text = X", "p.createScript('var t = 1')"),
            ("s.textContent = X", "p.createScript('var t = 2')"),
            ("s.src = X", "p.createScriptURL('https://a.test/x.js')"),
        ];
        for (sink, trusted) in cases {
            let plain = sink.replace('X', "'<b>plain</b>'");
            is(c, &format!("err(() => {{ {plain} }})"), "TypeError");
            let ok = sink.replace('X', trusted);
            is(c, &format!("err(() => {{ {ok} }})"), "none");
        }
        is(c, "s.src", "https://a.test/x.js");
        is(c, "s.textContent", "var t = 2");
        is(c, "m.innerHTML.includes('<s>4</s>') + ''", "true");
        // The wrong trusted type is a plain string, and so is an object with a toString.
        is(
            c,
            "err(() => { m.innerHTML = p.createScript('x') })",
            "TypeError",
        );
        is(c, "err(() => { s.text = p.createHTML('x') })", "TypeError");
        is(c, "err(() => { s.src = p.createScript('x') })", "TypeError");
        is(
            c,
            "err(() => { m.innerHTML = {toString() { return 'x' }} })",
            "TypeError",
        );
        // Null converts to the empty string, which is still a string.
        is(c, "err(() => { m.innerHTML = null })", "TypeError");
        // A refused assignment changed nothing.
        is(c, "s.src", "https://a.test/x.js");
        // The engine's own markup is not a sink.
        is(
            c,
            "document.implementation.createHTMLDocument('t').title",
            "t",
        );
        // Other elements' text and non-sink attributes are unaffected.
        is(c, "m.textContent = 'plain'; m.textContent", "plain");
        is(c, "s.type = 'module'; s.type", "module");
        // String timers need the event loop: see `lodestone/tests/trusted_types.rs`.
    });
}

#[test]
fn dynamic_compilation_needs_a_trusted_script_and_still_needs_unsafe_eval() {
    page(enforced(), |c| {
        c.eval(POLICY).unwrap();
        is(c, "err(() => eval('1'))", "EvalError");
        is(c, "err(() => Function('return 1'))", "EvalError");
        is(c, "err(() => new Function('a', 'return a'))", "EvalError");
        is(c, "String(Function(p.createScript('return 5'))())", "5");
        is(
            c,
            "String(new Function(p.createScript('a'), p.createScript('return a * 2'))(4))",
            "8",
        );
        // A parameter that is not trusted makes the whole compilation untrusted.
        is(
            c,
            "err(() => Function('b', p.createScript('return b')))",
            "EvalError",
        );
        // Deviation (Boa's hook sees strings only): a plain string equal to the data of a
        // TrustedScript made in this context compiles, as the trusted value itself would.
        is(c, "String(Function('a', 'return a * 2')(5))", "10");
        is(
            c,
            "String(Function(trustedTypes.emptyScript)())",
            "undefined",
        );
        // eval runs a TrustedScript, in the scope of the call when it is a direct one.
        is(
            c,
            "var ts = p.createScript('typeof x'); \
             (() => { let x = 1; return [eval(ts), (0, eval)(ts), eval(...[ts]), eval.call(0, ts)]; })().join()",
            "number,undefined,number,undefined",
        );
        // Also one that is no longer remembered for `Function`, and without lending its trust to
        // a string of the same text.
        is(
            c,
            "ts = p.createScript('8 + 0'); for (let i = 0; i < 64; i++) p.createScript('0;' + i); \
             eval(ts) + err(() => eval('8 + 0'))",
            "8EvalError",
        );
        // Another object does not have its text run.
        is(
            c,
            "var o = { toString: () => '1' }, h = p.createHTML('1'); String(eval(o) === o && eval(h) === h)",
            "true",
        );
        // A trusted value never overrides a missing 'unsafe-eval'.
        c.set_eval_allowed(false);
        is(c, "err(() => eval(p.createScript('7')))", "EvalError");
        is(
            c,
            "err(() => Function(p.createScript('return 5')))",
            "EvalError",
        );
        is(
            c,
            "err(() => eval(String(p.createScript('7'))))",
            "EvalError",
        );
    });
}

#[test]
fn the_default_policy_converts_refuses_and_throws() {
    page(enforced(), |c| {
        c.eval(
            "var seen = []; trustedTypes.createPolicy('default', { \
               createHTML(v, type, sink) { seen.push(type + '|' + sink); \
                 if (v === 'throw') throw new RangeError('no'); \
                 return v === 'null' ? null : v.replace('bad', 'ok'); }, \
               createScript(v, type, sink) { seen.push(type + '|' + sink); \
                 return v.startsWith('allowed') ? v : v + ' changed'; } });",
        )
        .unwrap();
        is(c, "m.innerHTML = '<b>bad</b>'; m.innerHTML", "<b>ok</b>");
        is(c, "seen.join()", "TrustedHTML|Element innerHTML");
        is(c, "err(() => { m.innerHTML = 'null' })", "TypeError");
        is(c, "err(() => { m.innerHTML = 'throw' })", "RangeError");
        is(c, "m.innerHTML", "<b>ok</b>");
        // No createScriptURL: refused.
        is(
            c,
            "err(() => { s.src = 'https://a.test/y.js' })",
            "TypeError",
        );
        // The script sinks use the converted string.
        is(c, "s.text = 'var x'; s.text", "var x changed");
        // Compilation runs only when the default policy returns the source unchanged.
        is(c, "seen = []; String(eval('allowed = 3'))", "3");
        is(c, "seen.join()", "TrustedScript|eval");
        is(c, "err(() => eval('1 + 1'))", "EvalError");
        is(
            c,
            "seen = []; err(() => Function('a', 'return a'))",
            "EvalError",
        );
        is(c, "seen.join()", "TrustedScript|Function");
        // A second default policy is refused.
        is(
            c,
            "err(() => trustedTypes.createPolicy('default', {}))",
            "TypeError",
        );
    });
}

#[test]
fn policy_names_follow_the_allow_list_and_duplicates() {
    let policy = Some(Policy {
        require: None,
        names: Some((vec!["a", "default"], false)),
        sample: false,
    });
    page(policy, |c| {
        is(c, "trustedTypes.createPolicy('a', {}).name", "a");
        is(
            c,
            "err(() => trustedTypes.createPolicy('a', {}))",
            "TypeError",
        );
        is(
            c,
            "err(() => trustedTypes.createPolicy('b', {}))",
            "TypeError",
        );
        is(
            c,
            "trustedTypes.createPolicy('default', {}).name",
            "default",
        );
        // Without a requirement, strings still reach the sinks.
        is(c, "m.innerHTML = '<b>x</b>'; m.innerHTML", "<b>x</b>");
    });
    let duplicates = Some(Policy {
        require: None,
        names: Some((vec!["a"], true)),
        sample: false,
    });
    page(duplicates, |c| {
        is(
            c,
            "trustedTypes.createPolicy('a', {}).name + trustedTypes.createPolicy('a', {}).name",
            "aa",
        );
    });
}

#[test]
fn violations_are_reported_in_the_page_and_report_only_refuses_nothing() {
    let report_only = Some(Policy {
        require: Some(true),
        names: Some((vec![], false)),
        sample: true,
    });
    page(report_only, |c| {
        c.eval(
            "var events = []; document.addEventListener('securitypolicyviolation', e => \
             events.push([e.violatedDirective, e.blockedURI, e.disposition, e.sample].join()));",
        )
        .unwrap();
        // Nothing is refused: the string and the policy creation go through.
        is(c, "m.innerHTML = '<b>x</b>'; m.innerHTML", "<b>x</b>");
        is(c, "trustedTypes.createPolicy('n', {}).name", "n");
        is(c, "String(eval('2'))", "2");
        c.flush_policy_batch(vec![], 0);
        is(
            c,
            "events.join(';')",
            // No sample: this script has no attributed location (see the `lodestone` test).
            "require-trusted-types-for,trusted-types-sink,report,;\
             trusted-types,trusted-types-policy,report,;\
             require-trusted-types-for,trusted-types-sink,report,",
        );
    });
    page(enforced(), |c| {
        c.eval(
            "var events = []; document.addEventListener('securitypolicyviolation', e => \
             events.push([e.violatedDirective, e.blockedURI, e.disposition, e.sample].join()));",
        )
        .unwrap();
        is(c, "err(() => { m.innerHTML = 'secret' })", "TypeError");
        c.flush_policy_batch(vec![], 0);
        // No 'report-sample': no sample.
        is(
            c,
            "events.join(';')",
            "require-trusted-types-for,trusted-types-sink,enforce,",
        );
    });
}

#[test]
fn report_only_still_runs_the_default_policy() {
    let report_only = Some(Policy {
        require: Some(true),
        names: None,
        sample: false,
    });
    page(report_only, |c| {
        c.eval(
            "trustedTypes.createPolicy('default', {createHTML(v) { \
               if (v === 'throw') throw new RangeError('no'); return v === 'null' ? null : v + '!'; }});",
        )
        .unwrap();
        // The spec's "Get Trusted Type compliant string" includes report-only policies: the
        // conversion is used, its exception propagates, and no conversion refuses nothing.
        is(c, "m.innerHTML = 'a'; m.innerHTML", "a!");
        is(c, "err(() => { m.innerHTML = 'throw' })", "RangeError");
        is(c, "m.innerHTML = 'null'; m.innerHTML", "null");
    });
}

#[test]
fn a_failed_install_leaves_the_live_record_to_the_next_one() {
    page(enforced(), |c| {
        c.eval(
            "function plain(n) { return n ? plain(n - 1) : 1 } \
             function deep(n) { return n ? deep(n - 1) : typeof trustedTypes } 1",
        )
        .unwrap();
        // The deepest call that fits without the binding fails when it has to install it...
        let deepest = crate::deepest_call(|source| c.eval(source));
        assert!(c.eval(&format!("deep({deepest})")).is_err());
        // ... and the install runs again from a shallower call.
        let ok = (0..deepest)
            .rev()
            .find_map(|k| c.eval(&format!("deep({k})")).ok());
        assert_eq!(ok, Some(Value::String("object".into())));
        c.eval(POLICY).unwrap();
        is(
            c,
            "var h = p.createHTML('<u>z</u>'); TrustedHTML.prototype.toString = () => 'no'; \
             m.innerHTML = h; m.innerHTML",
            "<u>z</u>",
        );
        is(
            c,
            "trustedTypes.createPolicy('default', {createHTML: v => v + '?'}); \
             m.innerHTML = 'q'; m.innerHTML",
            "q?",
        );
    });
}

#[test]
fn checks_do_not_install_the_binding_or_hold_the_document() {
    page(enforced(), |c| {
        // A refusal without any trusted value: the binding need not be installed.
        is(c, "err(() => { m.innerHTML = 'x' })", "TypeError");
        // The default policy may use the document while a sink is pending.
        c.eval(
            "trustedTypes.createPolicy('default', {createHTML(v) { \
               m.setAttribute('data-seen', document.body.childNodes.length); return v; }});",
        )
        .unwrap();
        is(
            c,
            "m.innerHTML = '<b>y</b>'; m.innerHTML + m.dataset.seen",
            "<b>y</b>3",
        );
    });
}
