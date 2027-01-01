//! Contenteditable breaks through `execCommand`: `insertLineBreak` and `insertParagraph` follow
//! the caret's `white-space` and `display`, `insertText` of a line feed splits like
//! `insertParagraph`, the default paragraph separator is honoured, and temporary inline styles
//! (italic typing style and inline ancestors) move into the new line or paragraph.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, Key, Modifiers, Url, View, ViewConfig, ViewEvent,
};

fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(body: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 400,
            height: 200,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(
        &format!(
            "<!DOCTYPE html><style>body{{margin:0}} .pre{{white-space:pre}} \
             .prewrap{{white-space:pre-wrap}} .preline{{white-space:pre-line}} \
             .nw{{white-space:nowrap}} .inline{{display:inline}} .ib{{display:inline-block}}</style>{body}"
        ),
        Url::parse("https://a.test/").unwrap(),
    );
    v.pump(std::time::Instant::now());
    v.drain_events();
    v
}

fn messages(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn errors(events: &[ViewEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            ViewEvent::ScriptError { message } => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn run(v: &mut View, source: &str) -> Vec<String> {
    assert!(v.evaluate_script(source), "the script runs");
    v.pump(std::time::Instant::now());
    let events = v.drain_events();
    assert!(errors(&events).is_empty(), "{events:?}");
    messages(&events)
}

/// The JSON string form of `text` (from `JSON.stringify` in the page).
fn json(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn insert_line_break_follows_white_space_and_display() {
    big_stack(|| {
        let mut v = view(r#"<div id=h contenteditable>abc</div>"#);
        let lines = run(
            &mut v,
            r#"
            const h=document.getElementById('h'),s=getSelection();
            function run(ws,display,off){
              h.style.whiteSpace=ws;h.style.display=display;h.innerHTML='abc';
              h.focus();s.collapse(h.firstChild,off);h.getBoundingClientRect();
              return document.execCommand('insertlinebreak');
            }
            for(const ws of ['pre','pre-wrap','pre-line','nowrap','normal'])
              for(const display of ['block','inline','inline-block']){
                const end=run(ws,display,3);
                console.log('end',ws,display,end,JSON.stringify(h.innerHTML));
                run(ws,display,0);console.log('start',ws,display,JSON.stringify(h.innerHTML));
                run(ws,display,1);console.log('mid',ws,display,JSON.stringify(h.innerHTML));
              }
            h.style.whiteSpace='normal';h.style.display='block';
            for(const cls of ['pre','prewrap','preline','nw']){
              h.innerHTML='<p class="'+cls+'">abc</p>';
              h.focus();const t=h.firstChild.firstChild;s.collapse(t,3);h.getBoundingClientRect();
              const r=document.execCommand('insertlinebreak');
              console.log('par',cls,r,JSON.stringify(h.innerHTML));
            }
            "#,
        );
        let mut expected = Vec::new();
        for ws in ["pre", "pre-wrap", "pre-line", "nowrap", "normal"] {
            let significant = matches!(ws, "pre" | "pre-wrap" | "pre-line");
            for display in ["block", "inline", "inline-block"] {
                let (end, start, mid) = if significant {
                    ("abc\n\n", "\nabc", "a\nbc")
                } else {
                    ("abc<br><br>", "<br>abc", "a<br>bc")
                };
                expected.push(format!("end {ws} {display} true {}", json(end)));
                expected.push(format!("start {ws} {display} {}", json(start)));
                expected.push(format!("mid {ws} {display} {}", json(mid)));
            }
        }
        for cls in ["pre", "prewrap", "preline", "nw"] {
            let significant = matches!(cls, "pre" | "prewrap" | "preline");
            let tag = format!("<p class=\"{cls}\">");
            let inner = if significant {
                format!("{tag}abc\n\n</p>")
            } else {
                format!("{tag}abc<br><br></p>")
            };
            expected.push(format!("par {cls} true {}", json(&inner)));
        }
        assert_eq!(lines, expected);
    });
}

#[test]
fn enter_in_an_inline_pre_host_inserts_a_line_feed() {
    big_stack(|| {
        let mut v =
            view(r#"<div id=h contenteditable style="display:inline;white-space:pre">abc</div>"#);
        v.evaluate_script(
            "document.getElementById('h').focus();getSelection().collapse(document.getElementById('h').firstChild,3);document.getElementById('h').getBoundingClientRect()",
        );
        for pressed in [true, false] {
            v.send_input(InputEvent::Key {
                key: Key::Enter,
                modifiers: Modifiers::default(),
                pressed,
            });
        }
        v.pump(std::time::Instant::now());
        v.drain_events();
        let lines = run(
            &mut v,
            "console.log(JSON.stringify(document.getElementById('h').innerHTML))",
        );
        assert_eq!(lines, [json("abc\n\n")]);
    });
}

#[test]
fn insert_paragraph_splits_blocks_and_inline_hosts() {
    big_stack(|| {
        let mut v = view(
            r#"<div id=h contenteditable>abc</div><div id=w><div class=inline id=old></div></div>"#,
        );
        let lines = run(
            &mut v,
            r#"
            const h=document.getElementById('h'),s=getSelection();
            function at(ws,display,html,off){
              h.style.whiteSpace=ws;h.style.display=display;h.innerHTML=html;
              h.focus();
              const t=html.startsWith('<')?h.firstChild.firstChild:h.firstChild;
              s.collapse(t,off);h.getBoundingClientRect();
            }
            for(const sep of ['div','p']){
              document.execCommand('defaultparagraphseparator',false,sep);
              at('pre','block','abc',3);
              console.log('block',sep,'end',document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('pre','block','abc',0);
              console.log('block',sep,'start',document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('pre','block','abc',1);
              console.log('block',sep,'mid',document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('pre','block','abc',3);
              console.log('text',sep,'end',document.execCommand('inserttext',false,'\n'),JSON.stringify(h.innerHTML));
              at('pre','inline','abc',3);
              console.log('inline',sep,document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('nowrap','inline','abc',3);
              console.log('inline-nw',sep,document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('pre','inline-block','abc',1);
              console.log('ib',sep,document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
              at('pre','inline','<p class="pre">abc</p>',3);
              console.log('inline-par',sep,document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
            }
            for(const tag of ['p','div'])
              for(const cls of ['','inline','ib']){
                const attr=cls?' class="'+cls+'"':'';
                const open='<'+tag+attr+'>',close='</'+tag+'>';
                for(const [off,label] of [[3,'end'],[0,'start'],[1,'mid']]){
                  at('pre','block',open+'abc'+close,off);
                  console.log('par',tag,cls,label,document.execCommand('insertparagraph'),JSON.stringify(h.innerHTML));
                }
              }
            console.log('badsep',document.execCommand('defaultparagraphseparator',false,'section'));
            "#,
        );
        let mut expected = Vec::new();
        for sep in ["div", "p"] {
            expected.push(format!(
                "block {sep} end true {}",
                json(&format!("abc<{sep}><br></{sep}>"))
            ));
            expected.push(format!(
                "block {sep} start true {}",
                json(&format!("<{sep}><br></{sep}>abc"))
            ));
            expected.push(format!(
                "block {sep} mid true {}",
                json(&format!("a<{sep}>bc</{sep}>"))
            ));
            expected.push(format!(
                "text {sep} end true {}",
                json(&format!("abc<{sep}><br></{sep}>"))
            ));
            expected.push(format!("inline {sep} true {}", json("abc\n\n")));
            expected.push(format!("inline-nw {sep} true {}", json("abc<br><br>")));
            expected.push(format!("ib {sep} true {}", json("a\nbc")));
            expected.push(format!(
                "inline-par {sep} true {}",
                json("<p class=\"pre\">abc</p><p class=\"pre\"><br></p>")
            ));
        }
        for tag in ["p", "div"] {
            for cls in ["", "inline", "ib"] {
                let attr = if cls.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"{cls}\"")
                };
                let (end, start, mid) = if cls.is_empty() {
                    (
                        format!("<{tag}>abc</{tag}><{tag}><br></{tag}>"),
                        format!("<{tag}><br></{tag}><{tag}>abc</{tag}>"),
                        format!("<{tag}>a</{tag}><{tag}>bc</{tag}>"),
                    )
                } else {
                    (
                        format!("<{tag}{attr}>abc</{tag}><div><{tag}{attr}><br></{tag}></div>"),
                        format!("<div><{tag}{attr}><br></{tag}></div><{tag}{attr}>abc</{tag}>"),
                        format!("<{tag}{attr}>a</{tag}><div><{tag}{attr}>bc</{tag}></div>"),
                    )
                };
                expected.push(format!("par {tag} {cls} end true {}", json(&end)));
                expected.push(format!("par {tag} {cls} start true {}", json(&start)));
                expected.push(format!("par {tag} {cls} mid true {}", json(&mid)));
            }
        }
        expected.push("badsep false".into());
        assert_eq!(lines, expected);
    });
}

#[test]
fn italic_typing_style_and_inline_ancestors_carry_into_the_next_line() {
    big_stack(|| {
        let mut v = view(r#"<div id=h contenteditable>abc</div>"#);
        let lines = run(
            &mut v,
            r#"
            const h=document.getElementById('h'),s=getSelection();
            document.execCommand('defaultparagraphseparator',false,'p');
            function setup(ws,display,html){
              h.style.whiteSpace=ws;h.style.display=display;h.innerHTML=html;
              h.focus();h.getBoundingClientRect();
              const t=html.startsWith('<')?h.firstChild.firstChild:h.firstChild;
              s.collapse(t,t.length);
            }
            for(const ws of ['pre','nowrap'])
              for(const display of ['block','inline','inline-block']){
                setup(ws,display,'abc');
                document.execCommand('italic');document.execCommand('insertlinebreak');
                document.execCommand('inserttext',false,'def');
                console.log('line',ws,display,JSON.stringify(h.innerHTML));
              }
            for(const [ws,display] of [['pre','block'],['nowrap','block'],['pre','inline'],['nowrap','inline-block']]){
              setup(ws,display,'abc');
              document.execCommand('italic');document.execCommand('insertparagraph');
              document.execCommand('inserttext',false,'def');
              console.log('para',ws,display,JSON.stringify(h.innerHTML));
            }
            for(const [ws,display] of [['pre','block'],['pre','inline'],['nowrap','inline']]){
              setup(ws,display,'<b>abc</b>');
              document.execCommand('insertparagraph');
              document.execCommand('inserttext',false,'def');
              console.log('bold',ws,display,JSON.stringify(h.innerHTML));
            }
            setup('pre','inline','abc');
            document.execCommand('italic');
            setup('pre','inline','abc');
            document.execCommand('insertlinebreak');
            document.execCommand('inserttext',false,'def');
            console.log('stale',JSON.stringify(h.innerHTML));
            setup('pre','inline','abc');
            document.execCommand('italic');document.execCommand('italic');
            document.execCommand('inserttext',false,'x');
            console.log('off',JSON.stringify(h.innerHTML));
            "#,
        );
        let mut expected = Vec::new();
        for ws in ["pre", "nowrap"] {
            for display in ["block", "inline", "inline-block"] {
                let inner = if ws == "pre" {
                    "abc\n<i>def</i>\n"
                } else {
                    "abc<br><i>def</i><br>"
                };
                expected.push(format!("line {ws} {display} {}", json(inner)));
            }
        }
        expected.push(format!("para pre block {}", json("abc<p><i>def</i></p>")));
        expected.push(format!(
            "para nowrap block {}",
            json("abc<p><i>def</i></p>")
        ));
        expected.push(format!("para pre inline {}", json("abc\n<i>def</i>\n")));
        expected.push(format!(
            "para nowrap inline-block {}",
            json("abc<br><i>def</i><br>")
        ));
        expected.push(format!(
            "bold pre block {}",
            json("<b>abc</b><p><b>def</b></p>")
        ));
        expected.push(format!("bold pre inline {}", json("<b>abc\ndef\n</b>")));
        expected.push(format!(
            "bold nowrap inline {}",
            json("<b>abc<br>def<br></b>")
        ));
        expected.push(format!("stale {}", json("abc\ndef\n")));
        expected.push(format!("off {}", json("abcx")));
        assert_eq!(lines, expected);
    });
}

#[test]
fn empty_hosts_deep_inlines_many_siblings_and_plaintext_only_are_bounded() {
    big_stack(|| {
        let mut v = view(r#"<div id=h contenteditable>abc</div>"#);
        // Each script stays far below the one-second script deadline, even when the
        // whole integration binary runs its tests in parallel.
        let lines = run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h'),s=getSelection();
            function empty(ws,cmd){
              h.style.whiteSpace=ws;h.style.display='block';h.innerHTML='';
              h.focus();s.collapse(h,0);h.getBoundingClientRect();
              return document.execCommand(cmd);
            }
            console.log('empty',empty('pre','insertlinebreak'),JSON.stringify(h.innerHTML));
            console.log('emptybr',empty('nowrap','insertlinebreak'),JSON.stringify(h.innerHTML));
            console.log('emptypar',empty('pre','insertparagraph'),JSON.stringify(h.innerHTML));
            })();
            "#,
        );
        assert_eq!(
            lines,
            [
                format!("empty true {}", json("\n\n")),
                format!("emptybr true {}", json("<br><br>")),
                format!("emptypar true {}", json("<p><br></p>")),
            ]
        );
        run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h');
            h.style.whiteSpace='nowrap';h.style.display='block';h.innerHTML='';
            })();
            "#,
        );
        for _ in 0..10 {
            run(
                &mut v,
                r#"
                (()=>{
                const h=document.getElementById('h');
                for(let i=0;i<2000;i++)h.appendChild(document.createTextNode(''));
                })();
                "#,
            );
        }
        let lines = run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h'),s=getSelection();
            h.focus();s.collapse(h,5000);h.getBoundingClientRect();
            const r=document.execCommand('insertlinebreak');
            console.log('many',r,h.childNodes.length>=20000);
            })();
            "#,
        );
        assert_eq!(lines, ["many true true"]);
        run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h');
            h.style.whiteSpace='pre';h.style.display='block';h.innerHTML='';
            h.focus();
            })();
            "#,
        );
        for _ in 0..4 {
            run(
                &mut v,
                r#"
                (()=>{
                const h=document.getElementById('h');
                let n=h;
                while(n.firstChild)n=n.firstChild;
                for(let i=0;i<100;i++){const e=document.createElement('span');n.appendChild(e);n=e}
                })();
                "#,
            );
        }
        let lines = run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h'),s=getSelection();
            let n=h;
            while(n.firstChild)n=n.firstChild;
            const t=document.createTextNode('x');n.appendChild(t);
            h.getBoundingClientRect();s.collapse(t,1);
            const r=document.execCommand('insertparagraph');
            console.log('deep',r,h.querySelectorAll('span').length>400,!!h.querySelector('p'));
            })();
            "#,
        );
        assert_eq!(lines, ["deep true true true"]);
        let lines = run(
            &mut v,
            r#"
            (()=>{
            const h=document.getElementById('h'),s=getSelection();
            h.setAttribute('contenteditable','plaintext-only');
            h.style.whiteSpace='pre';h.style.display='block';h.innerHTML='ab';
            h.focus();s.collapse(h.firstChild,1);h.getBoundingClientRect();
            const r=document.execCommand('insertparagraph');
            console.log('plain',r,JSON.stringify(h.innerHTML));
            })();
            "#,
        );
        assert_eq!(lines, [format!("plain true {}", json("a\nb"))]);
    });
}
