//! Shadow DOM through the public API: declarative and scripted shadow roots are styled, laid out
//! and painted as the flat tree, input reaches what a slot shows, and later changes keep the
//! page as a load from scratch would have it.

use lodestone::*;

/// Runs `body` on a thread with the stack that scripts need.
fn big_stack(body: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(body)
        .expect("spawn the script thread")
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

fn view(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut v = engine.create_view(
        ViewConfig {
            width: 300,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    v.load_html(html, Url::parse("https://a.test/").unwrap());
    v
}

const BASE: &str = "<!doctype html><style>body{margin:0;font:16px/20px sans-serif}</style>";

/// The console messages of the page so far.
fn log(v: &mut View) -> Vec<String> {
    v.pump(std::time::Instant::now());
    v.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            ViewEvent::ScriptError { message } => Some(format!("error: {message}")),
            _ => None,
        })
        .collect()
}

/// `html` paints as `flat` does.
fn same(html: &str, flat: &str) {
    let [mut a, mut b] = [html, flat].map(|h| view(&format!("{BASE}{h}")));
    assert_eq!(log(&mut a), Vec::<String>::new());
    let (x, y) = (a.render(), b.render());
    if x.rgba != y.rgba {
        let (w, n) = (x.width as usize, x.rgba.len() / 4);
        let i = (0..n)
            .find(|i| x.rgba[i * 4..i * 4 + 4] != y.rgba[i * 4..i * 4 + 4])
            .unwrap();
        panic!("differs at {}, {}: {html}", i % w, i / w);
    }
    a.debug_check_incremental_layout().unwrap();
}

fn click(v: &mut View, x: f32, y: f32) {
    let button = PointerButton::Primary;
    let modifiers = Modifiers::default();
    v.send_input(InputEvent::PointerMove { x, y });
    v.send_input(InputEvent::PointerDown {
        x,
        y,
        button,
        modifiers,
    });
    v.send_input(InputEvent::PointerUp {
        x,
        y,
        button,
        modifiers,
    });
}

#[test]
fn a_shadow_tree_is_laid_out_in_place_of_the_children() {
    big_stack(|| {
        same(
            "<div><template shadowrootmode=open><p>Inside <b>shadow</b></p></template>Not shown</div>
             <p>After</p>",
            "<div><p>Inside <b>shadow</b></p></div><p>After</p>",
        );
        // Slots by name, the default slot, fallback content and slotted text.
        same(
            "<div><template shadowrootmode=closed><h2><slot name=title>None</slot></h2>
               <p>[<slot></slot>]</p><i><slot name=none>Fallback</slot></i></template>
             Some <b>bold</b> text<span slot=title>Title</span><u slot=gone>Not shown</u></div>",
            "<div><h2><span>Title</span></h2><p>[ Some <b>bold</b> text]</p><i>Fallback</i></div>",
        );
        // Slotted items are items of the flex and grid container and rows of the table.
        same(
            "<div><template shadowrootmode=open><style>div{display:flex;gap:10px}
               ::slotted(p){flex:1;background:lime;margin:0}</style><div><slot></slot><b>x</b></div>
             </template><p>1</p><p>2</p></div>",
            "<div style='display:flex;gap:10px'><p style='flex:1;background:lime;margin:0'>1</p><p
              style='flex:1;background:lime;margin:0'>2</p><b>x</b></div>",
        );
        same(
            "<section><template shadowrootmode=open><style>:host{display:grid;
               grid-template-columns:50px 80px}</style><slot name=b></slot><slot></slot></template>
             <i>1</i><i slot=b>2</i><i>3</i></section>",
            "<section style='display:grid;grid-template-columns:50px 80px'
               ><i>2</i><i>1</i><i>3</i></section>",
        );
        // Lists count in the flat tree, and an absolute box finds its containing block there.
        same(
            "<div><template shadowrootmode=open><ol><li>a</li><slot></slot><li>d</li></ol>
             </template><li>b</li><li>c</li></div>",
            "<div><ol><li>a</li><li>b</li><li>c</li><li>d</li></ol></div>",
        );
        same(
            "<div><template shadowrootmode=open><div style='position:relative;margin:40px;height:50px'
               ><slot></slot></div></template><b style='position:absolute;right:0;bottom:0'>x</b></div>",
            "<div><div style='position:relative;margin:40px;height:50px'
               ><b style='position:absolute;right:0;bottom:0'>x</b></div></div>",
        );
    });
}

#[test]
fn nested_trees_pass_slotted_content_on() {
    big_stack(|| {
        same(
            "<div><template shadowrootmode=open><section><template shadowrootmode=open>
               <style>p{border:2px solid red}</style><p>(<slot></slot>)</p></template>
               <b><slot></slot></b> and <slot name=x></slot></section></template>
             one<i slot=x>two</i></div>",
            "<div><section><p style='border:2px solid red'>( <b> one</b> and <i>two</i>)</p>
             </section></div>",
        );
    });
}

#[test]
fn scripts_build_and_change_shadow_trees() {
    big_stack(|| {
        same(
            "<x-card>Text</x-card><x-card><b>Bold</b></x-card><script>
             const sheet = new CSSStyleSheet();
             customElements.define('x-card', class extends HTMLElement {
               constructor() {
                 super();
                 const root = this.attachShadow({mode: 'closed'});
                 root.innerHTML = '<style>p{color:red}</style><p part=line><slot></slot></p>';
                 root.adoptedStyleSheets = [sheet];
               }
             });
             sheet.replaceSync(':host{display:block;background:yellow} p{color:blue;margin:10px}');
             </script>",
            "<div style='background:yellow'><p style='color:blue;margin:10px'>Text</p></div><div
               style='background:yellow'><p style='color:blue;margin:10px'><b>Bold</b></p></div>",
        );
        let mut v = view(&format!(
            "{BASE}<div id=h>a<i slot=s>b</i></div><p>after</p><script>
             const h = document.getElementById('h');
             const root = h.attachShadow({{mode: 'open'}});
             const steps = [
               () => root.innerHTML = '<p>x</p><slot></slot><hr><slot name=s>none</slot>',
               () => h.append('more'),
               () => h.querySelector('i').slot = '',
               () => root.querySelector('p').textContent = 'longer text',
               () => root.querySelector('slot').name = 's',
               () => h.querySelector('i').slot = 's',
               () => root.adoptedStyleSheets = [new CSSStyleSheet()],
               () => root.adoptedStyleSheets[0].replaceSync('::slotted(i){{color:red;display:block}}'),
               () => root.adoptedStyleSheets[0].insertRule('p{{padding:9px}}'),
               () => root.adoptedStyleSheets = [],
               () => root.append(Object.assign(document.createElement('style'),
                        {{textContent: ':host{{border:3px solid}} hr{{height:7px}}'}})),
               () => root.querySelector('style').remove(),
               () => h.querySelector('i').remove(),
               () => h.replaceChildren(),
               () => root.replaceChildren(),
             ];
             let n = 0;
             setInterval(() => {{ if (n < steps.length) {{ steps[n++]();
               console.log(n, h.getBoundingClientRect().height); }} }}, 10);
             </script>"
        ));
        let mut heights = Vec::new();
        let start = std::time::Instant::now();
        while heights.len() < 15 && start.elapsed().as_secs() < 60 {
            for line in log(&mut v) {
                assert!(!line.starts_with("error"), "{line}");
                heights.push(line);
                v.render();
                v.debug_check_incremental_layout()
                    .unwrap_or_else(|e| panic!("after {heights:?}: {e}"));
            }
        }
        // p 20+16 (its top margin is outside), the slot's line 20, hr 8+2+8, the named slot's 20.
        let heights: Vec<f32> = heights
            .iter()
            .map(|l| l.split(' ').nth(1).unwrap().parse().unwrap())
            .collect();
        assert_eq!(
            heights,
            [
                94., 94., 94., 94., 66., 94., 94., 94., 112., 94., 123., 94., 66., 66., 0.
            ]
        );
    });
}

#[test]
fn scripts_read_geometry_and_styles_of_the_flat_tree() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<main style='position:relative'><div id=h><template shadowrootmode=open>
               <style>div{{position:relative;margin:10px;padding:5px;color:rgb(1,2,3);height:60px}}
                 ::slotted(b){{display:block;width:40px;height:20px}}</style>
               <div id=in><slot></slot></div></template><b id=b>x</b><i id=i slot=no>y</i></div>
             </main><script>
             const $ = id => document.getElementById(id);
             const box = e => {{ const r = e.getBoundingClientRect();
               return [r.x, r.y, r.width, r.height].join() }};
             const root = $('h').shadowRoot, inner = root.getElementById('in');
             console.log(box($('b')), box($('h')), box($('i')), box(inner));
             console.log($('b').offsetParent.localName, $('b').offsetLeft, $('b').offsetTop,
               inner.offsetParent.localName, inner.offsetTop, $('i').offsetParent);
             console.log(getComputedStyle($('b')).color, getComputedStyle($('b')).display,
               getComputedStyle(inner).height, getComputedStyle(root.querySelector('slot')).display);
             console.log(JSON.stringify([getComputedStyle($('i')).color,
               getComputedStyle($('i')).display, getComputedStyle($('i')).width]));
             console.log(document.elementFromPoint(20, 20).id, root.elementFromPoint(20, 20).id,
               document.elementFromPoint(200, 20).id, root.elementFromPoint(200, 20).id);
             </script>"
        ));
        assert_eq!(
            log(&mut v),
            [
                "15,15,40,20 0,10,300,70 0,0,0,0 10,10,280,70",
                "main 15 5 main 0 null",
                "rgb(1, 2, 3) block 60px contents",
                "[\"\",\"\",\"\"]",
                "b b h in",
            ]
        );
    });
}

#[test]
fn input_reaches_what_the_slots_show() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<style>#l:hover b{{color:red}}</style>
             <a id=l href='#there'><b slot=x>Link</b></a>
             <div id=h><template shadowrootmode=open><style>div{{height:30px}}
               :host(:hover) div{{height:50px}} button{{display:block;height:20px;border:0}}
               a{{display:block}}</style>
               <div id=in><slot></slot></div><button id=go>Go</button>
               <a href='#inner'><slot name=t></slot></a></template>
               <span id=s>word</span><span slot=t>Follow</span></div><script>
             const h = document.getElementById('h');
             const path = e => e.composedPath().map(n => n.id || n.localName || n.nodeName);
             document.addEventListener('click', e => console.log('doc', e.target.id));
             h.shadowRoot.addEventListener('click', e =>
               console.log('root', e.target.id, path(e).slice(0, 5).join('>')));
             h.shadowRoot.getElementById('go').addEventListener('focus', () => console.log('focus',
               document.activeElement.id, h.shadowRoot.activeElement.id));
             </script>"
        ));
        v.render();
        click(&mut v, 10., 30.);
        assert_eq!(
            log(&mut v),
            ["root s s>slot>in>#document-fragment>h", "doc s"]
        );
        // The host is hovered now: its 30 px box is 50 px tall.
        v.render();
        v.debug_check_incremental_layout().unwrap();
        click(&mut v, 10., 80.);
        assert_eq!(
            log(&mut v),
            [
                "focus h go",
                "root go go>#document-fragment>h>body>html",
                "doc h"
            ]
        );
        // The link around the slot is followed.
        click(&mut v, 10., 100.);
        v.pump(std::time::Instant::now());
        assert_eq!(v.url().unwrap().fragment(), Some("inner"));
    });
}

#[test]
fn text_is_found_selected_and_read_in_flat_order() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<div><template shadowrootmode=open><p>one <slot name=b></slot></p>
             <p><slot></slot> four</p></template>three<b slot=b>two</b><i slot=no>never</i></div>"
        ));
        v.render();
        v.select_all();
        let text = v.selected_text();
        let words: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(words, ["one", "two", "three", "four"]);
        assert_eq!(v.find("two", FindOptions::default()).matches, 1);
        assert_eq!(v.find("never", FindOptions::default()).matches, 0);
    });
}

#[test]
fn tab_moves_through_the_flat_tree() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<button id=a>a</button><div id=h><template shadowrootmode=open>
             <button id=b>b</button><slot></slot><button id=d>d</button></template>
             <button id=c>c</button><button id=never slot=no>n</button></div>
             <button id=e>e</button>"
        ));
        v.render();
        let mut seen = Vec::new();
        for _ in 0..5 {
            for pressed in [true, false] {
                v.send_input(InputEvent::Key {
                    key: Key::Tab,
                    modifiers: Modifiers::default(),
                    pressed,
                });
            }
            seen.push(v.focused_id().unwrap_or_default());
        }
        assert_eq!(seen, ["a", "b", "c", "d", "e"]);
    });
}

#[test]
fn ids_and_base_elements_in_shadow_trees_do_not_reach_the_document() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<div><template shadowrootmode=open><base href='https://evil.test/'>
             <p id=x style='height:500px'>in</p><meta http-equiv=refresh content='0;url=/no'>
             </template></div><p id=y>y</p>
             <script>console.log(document.baseURI, document.getElementById('x'),
               document.querySelectorAll('p').length)</script>"
        ));
        assert_eq!(log(&mut v), ["https://a.test/ null 1"]);
        v.mutate(|d| assert!(d.element_by_id("x").is_none() && d.element_by_id("y").is_some()));
    });
}

#[test]
fn only_the_unsafe_parsers_read_declarative_roots() {
    big_stack(|| {
        let mut v = view(
            "<div id=a></div><script>
             const markup = '<p id=p><template shadowrootmode=open><b>x</b></template></p>';
             const a = document.getElementById('a');
             const has = () => !!a.firstChild.shadowRoot + ' ' + !!a.querySelector('template');
             a.innerHTML = markup; console.log(has());
             a.setHTMLUnsafe(markup); console.log(has(), a.firstChild.shadowRoot.innerHTML);
             a.setHTMLUnsafe('<template shadowrootmode=closed>y</template>z');
             console.log(a.shadowRoot, a.innerHTML);
             const parse = d => !!d.getElementById('p').shadowRoot;
             console.log(parse(new DOMParser().parseFromString(markup, 'text/html')),
               parse(Document.parseHTMLUnsafe(markup)));
             </script>",
        );
        assert_eq!(
            log(&mut v),
            ["false true", "true false <b>x</b>", "null z", "false true"]
        );
    });
}

#[test]
fn a_host_can_delegate_its_focus() {
    big_stack(|| {
        let mut v = view(&format!(
            "{BASE}<button id=a>a</button><div id=h tabindex=0><template shadowrootmode=open
             shadowrootdelegatesfocus><style>:host(:focus-within) p{{color:red}}</style>
             <p style='height:40px;margin:0'>click</p>
             <section id=s><template shadowrootmode=open shadowrootdelegatesfocus>
               <button id=in>in</button></template></section>
             <button id=b autofocus>b</button></template></div><script>
             const $ = id => document.getElementById(id), h = $('h'), root = h.shadowRoot;
             const now = () => [document.activeElement.id, root.activeElement?.id].join('>');
             h.focus(); console.log(now());
             root.getElementById('s').focus(); console.log(now());
             h.focus(); console.log(now());
             h.blur(); console.log(now());
             $('a').focus(); console.log(now());
             </script>"
        ));
        assert_eq!(log(&mut v), ["h>b", "h>s", "h>s", "h>s", "a>"]);
        v.render();
        click(&mut v, 10., 40.);
        assert_eq!(v.focused_id().as_deref(), Some("b"));
        // The host itself is no stop.
        let mut seen = Vec::new();
        v.mutate(|_| ());
        for _ in 0..3 {
            for pressed in [true, false] {
                v.send_input(InputEvent::Key {
                    key: Key::Tab,
                    modifiers: Modifiers::default(),
                    pressed,
                });
            }
            seen.push(v.focused_id().unwrap_or_default());
        }
        assert_eq!(seen, ["a", "in", "b"]);
    });
}

#[test]
fn dialogs_and_popovers_open_in_shadow_trees() {
    big_stack(|| {
        let mut v = view(
            r#"<!doctype html><style>body{margin:0;height:400px}</style><div id=h></div><div id=k></div><script>
            const s=h.attachShadow({mode:'open'});
            s.innerHTML='<style>dialog{margin:0;padding:0;border:0;width:200px;height:100px;'+
              'position:fixed;left:100px;top:100px}button{margin:0;border:0;width:50px;height:50px}</style>'+
              '<dialog><form method=dialog><button value=v>ok</button></form></dialog>';
            const d=s.querySelector('dialog');
            d.showModal();
            console.log(d.open,d.matches(':modal'),document.activeElement===h,s.activeElement.localName);
            const t=k.attachShadow({mode:'closed'});
            t.innerHTML='<style>[popover]{margin:0;padding:0;border:0;position:fixed;left:0;top:0;'+
              'width:50px;height:50px}</style><div popover><i style="display:block;height:50px">in</i></div>';
            const p=t.querySelector('div');
            const state=()=>console.log(d.open,p.matches(':popover-open'));
            </script>"#,
        );
        assert_eq!(log(&mut v), ["true true true button"]);
        // The user's click on the button submits the form of the dialog, which closes it.
        click(&mut v, 125.0, 125.0);
        v.evaluate_script("console.log(d.open,d.returnValue);p.showPopover();state()");
        assert_eq!(log(&mut v), ["false v", "false true"]);
        // A click in the popover leaves it, a scripted one elsewhere too, the user's own does not.
        click(&mut v, 25.0, 25.0);
        v.evaluate_script("state();document.body.click();state()");
        assert_eq!(log(&mut v), ["false true", "false true"]);
        click(&mut v, 80.0, 60.0);
        v.evaluate_script("state()");
        assert_eq!(log(&mut v), ["false false"]);
        // A dialog that lost its `open` attribute opens again.
        v.evaluate_script(
            "d.showModal();d.removeAttribute('open');d.showModal();state();\
             d.remove();try{d.close();d.showModal()}catch(e){console.log(e.name)}",
        );
        assert_eq!(log(&mut v), ["true false", "InvalidStateError"]);
    });
}
