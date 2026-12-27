//! The script hook of `parse_document_with_script_hook`: when it is called, what the tree holds
//! at that moment, and that a hook which restructures the tree cannot make the parser panic.

use lode_dom::{Document, NodeData, NodeId};
use lode_html::{
    Parser, ParserOptions, Step, parse_document_with_script_hook, parse_fragment,
    serialize_html5lib,
};

const ON: ParserOptions = ParserOptions {
    scripting: true,
    keep_shadow_templates: false,
    srcdoc: false,
};

/// The text of every script the hook saw, and the serialized tree at that moment.
fn run(html: &str) -> (Vec<(String, String)>, Document) {
    let mut seen = Vec::new();
    let out = parse_document_with_script_hook(html, ON, &mut |doc, script| {
        seen.push((doc.text_content(script), serialize_html5lib(doc)));
    });
    in_steps(html, &seen, &out.document);
    (seen, out.document)
}

/// The parser that stops at each script sees the same as the hook.
fn in_steps(html: &str, seen: &[(String, String)], whole: &Document) {
    let mut doc = Document::new();
    let mut parser = Parser::new(html, ON);
    let mut stops = Vec::new();
    while let Step::Script(node, _) = parser.run(&mut doc) {
        // Module preload links are for the hook with links.
        if doc.is_element(node, "script") {
            stops.push((doc.text_content(node), serialize_html5lib(&doc)));
        }
    }
    assert_eq!(stops, seen, "{html}");
    assert_eq!(
        serialize_html5lib(&doc),
        serialize_html5lib(whole),
        "{html}"
    );
    // One that gets the text in parts makes the same tree, whatever they are.
    if html.len() < 2000 {
        for size in [1, 2, 3, 7] {
            let mut doc = Document::new();
            let mut parser = Parser::open(ON);
            let chars: Vec<char> = html.chars().collect();
            for part in chars.chunks(size) {
                parser.push(&part.iter().collect::<String>());
                while parser.run(&mut doc) != Step::More {}
            }
            parser.finish();
            while parser.run(&mut doc) != Step::End {}
            let (parts, whole) = (serialize_html5lib(&doc), serialize_html5lib(whole));
            assert_eq!(parts, whole, "{size} at a time: {html}");
        }
    }
}

#[test]
fn white_space_among_text_that_a_column_group_drops_stays() {
    let (_, doc) = run("<template><col>x y  z</template><script></script>");
    let tree = serialize_html5lib(&doc);
    assert!(tree.contains("<col>\n|         \"   \"\n"), "{tree}");
}

#[test]
fn text_that_comes_in_parts_is_there_as_far_as_it_goes() {
    let mut doc = Document::new();
    let mut parser = Parser::open(ON);
    let mut seen = Vec::new();
    for part in [
        "<p>on",
        "e t",
        "wo &am",
        "p; <",
        "b>x</b",
        "><!--",
        "c--><scr",
        "ipt>a<b</scri",
        "pt>",
        "end",
    ] {
        parser.push(part);
        let mut step = parser.run(&mut doc);
        while matches!(step, Step::Script(..)) {
            seen.push("script".to_owned());
            step = parser.run(&mut doc);
        }
        assert_eq!(step, Step::More);
        seen.push(doc.body().map_or_else(String::new, |b| doc.text_content(b)));
    }
    let texts = [
        "on",
        "one t",
        "one two ",
        "one two & ",
        "one two & x",
        "one two & x",
        "one two & x",
        "one two & xa<b",
        "script",
        "one two & xa<b",
        "one two & xa<bend",
    ];
    assert_eq!(seen, texts);
    parser.finish();
    assert_eq!(parser.run(&mut doc), Step::End);
}

#[test]
fn what_a_script_wrote_is_parsed_where_the_parser_stopped() {
    let mut doc = Document::new();
    let mut parser = Parser::new("<p>a<script></script>c<link rel=stylesheet>", ON);
    assert!(matches!(parser.run(&mut doc), Step::Script(..)));
    assert_eq!(parser.links(), 0);
    // The document may be changed, and what the parser is in may leave it.
    let p = doc
        .descendants(doc.root())
        .find(|&n| doc.is_element(n, "p"));
    doc.detach(p.expect("a paragraph"));
    doc.collect();
    assert!(parser.begin_writing());
    parser.push("<b>b</b><");
    // No further than what is written, and what follows is part of it.
    assert_eq!(parser.run(&mut doc), Step::More);
    assert_eq!(doc.text_content(p.expect("a paragraph")), "ab");
    parser.push("i class=x><script></script>e</i>");
    assert!(matches!(parser.run(&mut doc), Step::Script(..)));
    // That one writes too, before the rest of what the first wrote.
    assert!(parser.begin_writing());
    parser.push("d<");
    assert_eq!(parser.run(&mut doc), Step::More);
    parser.push("b>");
    parser.end_writing();
    assert_eq!(parser.run(&mut doc), Step::More);
    assert_eq!(doc.text_content(p.expect("a paragraph")), "abde");
    parser.end_writing();
    assert_eq!(parser.run(&mut doc), Step::End);
    assert_eq!(parser.links(), 1);
    assert_eq!(doc.text_content(p.expect("a paragraph")), "abdec");
    assert_eq!(doc.text_content(doc.body().expect("a body")), "");
    assert_eq!(parser.run(&mut doc), Step::End);
}

fn count_elements(doc: &Document, name: &str) -> usize {
    doc.descendants(doc.root())
        .filter(|&n| doc.is_element(n, name))
        .count()
}

#[test]
fn hook_runs_in_document_order_after_each_end_tag() {
    let (seen, _) = run("<p>a</p><script>one</script><p>b</p><script>two</script><p>c</p>");
    let texts: Vec<&str> = seen.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["one", "two"]);
}

#[test]
fn later_markup_is_not_in_the_tree_yet() {
    let (seen, _) = run("<p>before</p><script>1</script><p>after</p><script>2</script><i>last</i>");
    assert!(seen[0].1.contains("before"));
    assert!(seen[0].1.contains("<script>"));
    assert!(!seen[0].1.contains("after"));
    assert!(!seen[0].1.contains("last"));
    assert!(seen[1].1.contains("after"));
    assert!(!seen[1].1.contains("last"));
}

#[test]
fn the_script_element_is_closed_and_its_text_is_complete() {
    let (seen, _) = run("<script>if (a < b) { x = '</p>'; }</script>tail");
    assert_eq!(seen[0].0, "if (a < b) { x = '</p>'; }");
    // The hook runs after the pop: "tail" is not in the tree yet.
    assert!(!seen[0].1.contains("tail"));
}

#[test]
fn a_script_in_the_head_runs_before_the_body_exists() {
    let (seen, doc) = run("<head><script>h</script></head><body><p>x</p></body>");
    assert_eq!(seen.len(), 1);
    assert!(!seen[0].1.contains("<body>"));
    assert!(doc.body().is_some());
}

#[test]
fn a_mutation_by_the_hook_is_in_the_result_and_parsing_continues_around_it() {
    let mut calls = 0;
    let out = parse_document_with_script_hook(
        "<div id=a><script>x</script>tail</div><p>after</p>",
        ON,
        &mut |doc, script| {
            calls += 1;
            let parent = doc.node(script).parent().unwrap();
            doc.set_attribute(parent, "data-ran", "yes");
            let added = doc.create_text("[added]");
            doc.append_child(parent, added).unwrap();
        },
    );
    assert_eq!(calls, 1);
    let ser = serialize_html5lib(&out.document);
    assert!(ser.contains("data-ran=\"yes\""), "{ser}");
    let doc = &out.document;
    let div = doc
        .descendants(doc.root())
        .find(|&n| doc.is_element(n, "div"))
        .unwrap();
    // The hook's text sits between the script and the markup the parser read afterwards.
    assert!(doc.text_content(div).starts_with("x[added]"));
    assert!(doc.text_content(div).contains("tail"));
}

#[test]
fn a_hook_can_change_the_script_element_itself() {
    let out = parse_document_with_script_hook("<script>x</script><b>y</b>", ON, &mut |doc, s| {
        doc.set_attribute(s, "data-done", "1");
    });
    assert!(serialize_html5lib(&out.document).contains("data-done"));
}

#[test]
fn not_called_at_the_end_of_the_file_inside_a_script() {
    for html in [
        "<script>abc",
        "<script>abc</scr",
        "<script>abc</script",
        "<script>",
    ] {
        let (seen, doc) = run(html);
        assert!(seen.is_empty(), "{html}: {seen:?}");
        assert_eq!(count_elements(&doc, "script"), 1);
    }
}

#[test]
fn not_called_for_svg_script_or_template_script() {
    let (seen, _) = run("<svg><script>1</script></svg>");
    assert!(seen.is_empty());
    let (seen, _) = run("<template><script>1</script></template><script>2</script>");
    let texts: Vec<&str> = seen.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["2"]);
}

#[test]
fn not_called_for_fragments() {
    // There is no hook entry point for fragments; the element is still built.
    let out = parse_fragment("div", "<script>1</script><p>x");
    assert!(serialize_html5lib(&out.document).contains("script"));
}

#[test]
fn scripting_flag_only_changes_noscript() {
    let html = "<script>1</script><noscript><script>2</script></noscript>";
    let mut n = 0;
    let _ = parse_document_with_script_hook(
        html,
        ParserOptions {
            scripting: false,
            ..Default::default()
        },
        &mut |_, _| n += 1,
    );
    // Scripting off: the noscript content is markup and its script is called as well.
    assert_eq!(n, 2);
    let mut n = 0;
    let _ = parse_document_with_script_hook(html, ON, &mut |_, _| n += 1);
    // Scripting on: the noscript content is raw text, so there is no second script element.
    assert_eq!(n, 1);
}

#[test]
fn the_same_tree_as_parse_document_when_the_hook_does_nothing() {
    let html = "<!DOCTYPE html><title>t</title><script>a</script><table><script>b</script><tr><td>c\
                </table><script>d</script><p>e<b>f</p><script>g</script>";
    let plain = lode_html::parse_document_with_options(html, ON).document;
    let hooked = parse_document_with_script_hook(html, ON, &mut |_, _| {}).document;
    assert_eq!(serialize_html5lib(&plain), serialize_html5lib(&hooked));
}

#[test]
fn pins_taken_for_the_call_are_released() {
    let out =
        parse_document_with_script_hook("<div><b><script>x</script></b></div>", ON, &mut |_, _| {});
    let doc = &out.document;
    assert!(doc.descendants(doc.root()).all(|n| !doc.is_pinned(n)));
}

/// Runs `f` at the end of each script.
fn hostile(html: &str, mut f: impl FnMut(&mut Document, NodeId)) -> Document {
    parse_document_with_script_hook(html, ON, &mut |doc, script| f(doc, script)).document
}

const PAGE: &str = "<!DOCTYPE html><html><head><title>t</title><script>1</script><meta></head>\
    <body><form><b><i><p>one<script>2</script>two</b></i><table><tr><td><script>3</script>x\
    <tr><td>y</table></form><ul><li>a<li>b<script>4</script></ul><select><option>q</select>\
    <script>5</script><p>tail<script>6</script></body></html>";

fn detach_all_elements(doc: &mut Document) {
    let all: Vec<NodeId> = doc.descendants(doc.root()).collect();
    for n in all {
        if n != doc.root() && doc.element(n).is_some() {
            doc.detach(n);
        }
    }
}

#[test]
fn hook_detaches_every_element() {
    let doc = hostile(PAGE, |doc, _| detach_all_elements(doc));
    assert!(doc.live_count() > 1);
}

#[test]
fn hook_detaches_the_open_chain_and_the_parser_keeps_inserting_into_it() {
    let doc = hostile(
        "<div id=d><p><script>x</script>inside</p></div>after",
        |doc, s| {
            let parent = doc.node(s).parent().unwrap();
            doc.detach(parent);
        },
    );
    // `inside` went into the detached `p`, which is no longer in the tree.
    let ser = serialize_html5lib(&doc);
    assert!(!ser.contains("inside"), "{ser}");
    assert!(ser.contains("after"), "{ser}");
}

#[test]
fn hook_moves_the_body() {
    let doc = hostile(PAGE, |doc, _| {
        let (Some(body), Some(head)) = (doc.body(), doc.head()) else {
            return;
        };
        // Body into head (a legal move), then back under the document node.
        let _ = doc.append_child(head, body);
        let root = doc.root();
        let _ = doc.append_child(root, body);
    });
    assert!(doc.live_count() > 1);
}

#[test]
fn hook_removes_head_body_or_the_root_element() {
    for which in 0..3 {
        let doc = hostile(PAGE, |doc, _| {
            let n = match which {
                0 => doc.head(),
                1 => doc.body(),
                _ => doc.document_element(),
            };
            if let Some(n) = n {
                doc.detach(n);
            }
        });
        assert!(doc.live_count() > 1);
    }
}

#[test]
fn hook_may_collect_garbage_without_freeing_what_the_parser_holds() {
    // `collect` frees detached components nothing pins: the parser pins what it holds.
    let doc = hostile(PAGE, |doc, _| {
        detach_all_elements(doc);
        doc.collect();
    });
    assert!(doc.live_count() >= 1);
}

#[test]
fn hook_clears_the_whole_tree_and_adds_content() {
    let doc = hostile(PAGE, |doc, _| {
        let root = doc.root();
        let kids: Vec<NodeId> = doc.children(root).collect();
        for k in kids {
            doc.detach(k);
        }
        let h = doc.create_element("html", Vec::new());
        let _ = doc.append_child(root, h);
        doc.collect();
    });
    assert!(doc.document_element().is_some());
}

#[test]
fn hook_is_called_for_each_of_many_scripts() {
    let html = "<script></script>".repeat(5000);
    let mut n = 0;
    let _ = parse_document_with_script_hook(&html, ON, &mut |_, _| n += 1);
    assert_eq!(n, 5000);
}

#[test]
fn hook_creating_and_freeing_nodes_does_not_confuse_open_element_tracking() {
    let doc = hostile(PAGE, |doc, _| {
        for i in 0..50 {
            let e = doc.create_element("x-y", Vec::new());
            let t = doc.create_text(format!("{i}"));
            let _ = doc.append_child(e, t);
            doc.collect();
        }
    });
    assert!(doc.body().is_some());
}

#[test]
fn text_nodes_around_a_hook_stay_separate_from_the_script() {
    let doc = hostile("<p>a<script>x</script>b</p>", |_, _| {});
    let p = doc
        .descendants(doc.root())
        .find(|&n| doc.is_element(n, "p"))
        .unwrap();
    let kinds: Vec<&str> = doc
        .children(p)
        .map(|c| match doc.data(c) {
            NodeData::Text(_) => "text",
            NodeData::Element(_) => "element",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["text", "element", "text"]);
}

#[test]
fn modulepreload_notifications_are_opt_in_and_follow_source_order() {
    let html = r#"<link rel=preload><link rel="alternate MODULEPRELOAD" href=a.js>
        <template><link rel=modulepreload href=hidden.js></template>
        <script>one</script><link rel=modulepreload href=b.js>"#;
    assert_eq!(run(html).0.len(), 1);
    let mut seen = Vec::new();
    lode_html::parse_document_with_script_and_preload_hook(html, ON, &mut |doc, node, _| {
        seen.push(
            doc.element(node)
                .unwrap()
                .attr("href")
                .unwrap_or("script")
                .to_owned(),
        );
        None
    });
    assert_eq!(seen, ["a.js", "script", "b.js"]);
}

#[test]
fn the_hook_gets_where_each_script_text_starts() {
    let starts = |html: &str| {
        let mut seen = Vec::new();
        lode_html::parse_document_with_script_and_preload_hook(html, ON, &mut |doc, node, at| {
            seen.push((doc.text_content(node), at.map(|s| (s.line, s.column))));
            None
        });
        seen
    };
    // Lines split at LF, CR LF and lone CR; columns count characters, not bytes. The text
    // starts right after the start tag's `>`, attributes and all.
    let html = "<p>\u{e9}\u{e9}</p><script>a</script>\r\n<b>x</b>\r<script type=\"\n\">\nb</script>\n\
                <template><script>t</script></template><link rel=modulepreload href=m.js>\
                <svg><script>s</script></svg><script\n>c</script>";
    assert_eq!(
        starts(html),
        [
            ("a".to_owned(), Some((1, 18))),
            ("\nb".to_owned(), Some((4, 3))),
            (String::new(), None),
            ("c".to_owned(), Some((7, 2))),
        ]
    );
}

#[test]
fn text_the_hook_returns_is_parsed_next() {
    let mut seen = Vec::new();
    let html = "<!DOCTYPE html><body><script>a</script><p>end</p>\n<script>b</script>";
    let out =
        lode_html::parse_document_with_script_and_preload_hook(html, ON, &mut |doc, n, at| {
            let text = doc.text_content(n);
            seen.push((text.clone(), at.map(|s| (s.line, s.column))));
            match text.as_str() {
                // An open element and a script of its own, whose text goes in before the rest.
                "a" => Some("<b>one<script>c</script>two".into()),
                "c" => Some("<i>in</i>".into()),
                _ => None,
            }
        });
    let doc = out.document;
    let body = doc.body().unwrap();
    assert_eq!(doc.text_content(body), "aonecintwoend\nb");
    let b = doc.child_element(body, "b").unwrap();
    assert!(doc.child_element(b, "i").is_some() && doc.child_element(b, "p").is_some());
    let order: Vec<_> = seen.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(order, ["a", "c", "b"]);
    // The written text does not move the source's own positions.
    assert_eq!(seen[2].1, Some((2, 9)));
}
