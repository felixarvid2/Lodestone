use lode_js::*;
use std::thread;
fn main() {
    let kind = std::env::args().nth(1).unwrap();
    let depth: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let stack: usize = std::env::args().nth(3).unwrap().parse().unwrap();
    let src = match kind.as_str() {
        "paren" => format!("{}1{}", "(".repeat(depth), ")".repeat(depth)),
        "array" => format!("{}1{}", "[".repeat(depth), "]".repeat(depth)),
        "obj" => format!("{}1{}", "({a:".repeat(depth), "})".repeat(depth)),
        "block" => format!("{}{}", "{".repeat(depth), "}".repeat(depth)),
        "func" => format!(
            "{}1{}",
            "(function(){return ".repeat(depth),
            "})()".repeat(depth)
        ),
        "unary" => format!("{}1", "!".repeat(depth)),
        "plus" => format!("1{}", "+1".repeat(depth)),
        "tern" => format!("{}1{}", "1?1:".repeat(depth), ""),
        "assign" => format!("var a; {}1", "a=".repeat(depth)),
        "newnew" => format!("{}Object", "new ".repeat(depth)),
        "pow" => format!("1{}", "**1".repeat(depth)),
        "chain" => format!("a{}", ".b".repeat(depth)),
        _ => panic!(),
    };
    let r = thread::Builder::new()
        .stack_size(stack)
        .spawn(move || {
            let mut c = JsContext::new(Limits {
                max_nesting: usize::MAX,
                max_operator_run: usize::MAX,
                ..Limits::default()
            });
            c.eval(&src)
                .map(|_| ())
                .map_err(|e| e.to_string().chars().take(60).collect::<String>())
        })
        .unwrap()
        .join();
    println!("{kind} {depth} -> {:?}", r.map_err(|_| "panic"));
}
