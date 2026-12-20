//! Line-delimited, test-only driver. Each request gets a new Lodestone realm.
//! No filesystem or network loader is installed. Fixtures come from the parent.
use std::io::{self, BufRead, Write};

use boa_engine::{Context, Module, Script, Source};
use lode_js::{EventLoop, JsError, Limits, Value};
use serde_json::{Value as Json, json};
use std::rc::Rc;

const PRELUDE: &str = r#"
var $262 = {global:globalThis, evalScript: (0,eval)};
let __lode262done = 0;
function print(s) {
  if(s === 'Test262:AsyncTestComplete') __lode262done = __lode262done === 0 ? 1 : -1;
  else if(typeof s === 'string' && s.startsWith('Test262:AsyncTestFailure:')) __lode262done = -1;
}
"#;

fn run(case: &Json) -> Result<(), String> {
    let source = case["source"].as_str().ok_or("missing source")?;
    let module = case["module"] == true;
    let phase = case["phase"].as_str().unwrap_or("");
    let expected = case["type"].as_str().unwrap_or("");
    let limits = Limits::default();
    if source.len() > limits.max_source_bytes
        || !lode_js::check_nesting(source, limits.max_nesting, limits.max_operator_run)
    {
        return Err("source limit".into());
    }
    // Never execute a parse-negative test. Check early errors independently
    // of linking so a broken fixture cannot masquerade as a parser success.
    if matches!(phase, "parse" | "early" | "resolution") {
        let mut ctx = Context::default();
        let src = Source::from_bytes(source);
        let parsed = if module {
            Module::parse(src, None, &mut ctx).map(drop)
        } else {
            Script::parse(src, None, &mut ctx).map(drop)
        };
        if phase != "resolution" {
            return match parsed {
                Err(e)
                    if e.as_native().is_some_and(|e| e.is_syntax())
                        && expected == "SyntaxError" =>
                {
                    Ok(())
                }
                Err(e) => Err(format!("parse: {e}")),
                Ok(()) => Err("expected parse error".into()),
            };
        }
        parsed.map_err(|e| format!("early: {e}"))?;
    }
    let mut host = EventLoop::new(limits, Default::default());
    let js = host.js_mut();
    let url = case["url"].as_str().ok_or("missing url")?;
    // Resolution is URL based, but the only sources are the in-memory
    // fixtures supplied below. Never install a network or filesystem loader.
    let map = lode_js::modules::ImportMap::default();
    js.set_module_resolver(
        url,
        Rc::new(move |base, spec| {
            let base = url::Url::parse(base).map_err(|e| e.to_string())?;
            map.resolve(spec, &base).map(|u| u.to_string())
        }),
    );
    if let Some(files) = case["files"].as_object() {
        for (name, body) in files {
            js.add_module_source(name, body.as_str().ok_or("invalid fixture")?);
        }
    }
    js.eval(PRELUDE).map_err(|e| format!("prelude: {e}"))?;
    for lib in case["harness"].as_array().ok_or("missing harness")? {
        js.eval(lib.as_str().ok_or("invalid include")?)
            .map_err(|e| format!("harness: {e}"))?;
    }
    let report = if module {
        js.add_module_source(url, source);
        host.run_module_now(url, url)
    } else {
        host.run_script_now(source)
    }
    .map_err(|e| format!("queue: {e:?}"))?;
    match report.result {
        Err(JsError::Thrown(ref s))
            if matches!(phase, "runtime" | "resolution")
                && !expected.is_empty()
                && (s == expected
                    || s.split_once(':').is_some_and(|(name, _)| name == expected)) =>
        {
            return Ok(());
        }
        Err(e) => return Err(e.to_string()),
        Ok(_) if !phase.is_empty() => return Err(format!("expected {phase} {expected}")),
        Ok(_) => {}
    }
    if case["async"] == true {
        for task in host.run_until_idle() {
            task.result.map_err(|e| e.to_string())?;
        }
        if host.js_mut().eval("__lode262done") != Ok(Value::Number(1.0)) {
            return Err("async failure or missing completion".into());
        }
    }
    Ok(())
}

fn serve() -> io::Result<()> {
    for line in io::stdin().lock().lines() {
        let case: Json = serde_json::from_str(&line?)?;
        let result = run(&case);
        println!(
            "{}",
            json!({"error": result.err().map(|s|s.chars().take(240).collect::<String>())})
        );
        io::stdout().flush()?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(serve)?
        .join()
        .expect("test worker")
}
