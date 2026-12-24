//! Elements that are not shown neither take the focus nor keep it. The answers are Chromium's
//! for the same pages.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Url, View, ViewConfig, ViewEvent};

fn load(html: &str) -> View {
    let engine = Engine::new(EngineConfig {
        scripting: true,
        ..Default::default()
    });
    let mut view = engine.create_view(ViewConfig::default(), Box::new(AllowAll));
    view.load_html(html, Url::parse("https://a.test/").unwrap());
    view
}

fn said(view: &mut View) -> Vec<String> {
    view.drain_events()
        .into_iter()
        .filter_map(|e| match e {
            ViewEvent::Console { message, .. } => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn script_cannot_focus_what_is_not_shown() {
    let mut view = load(
        "<!DOCTYPE html><style>.none{display:none}.hid{visibility:hidden}.skip{content-visibility:hidden}</style>
        <button id=a>a</button><button id=b class=none>b</button><div class=none><button id=c>c</button></div>
        <button id=d class=hid>d</button><div class=hid><button id=e>e</button>
        <button id=f style='visibility:visible'>f</button></div>
        <div class=skip><button id=g>g</button></div><span class=skip><button id=h>h</button></span>
        <div class=skip id=i tabindex=0>i</div><button id=j style='display:contents'>j</button>
        <div hidden style='display:block'><button id=k>k</button></div>
        <details><summary id=l>l</summary><button id=m>m</button></details>
        <div style='height:0;overflow:hidden;opacity:0'><button id=n>n</button></div>
        <div id=host><button id=o>o</button></div>
        <script>
        host.attachShadow({mode:'open'}).innerHTML='no slot';
        let on='',off='';
        for(const id of 'abcdefghijklmno'){
            const el=document.getElementById(id);el.focus();
            if(document.activeElement===el)on+=id;else off+=id;
            document.activeElement.blur();
        }
        console.log(on+' '+off);
        b.style.display='inline';b.focus();console.log(document.activeElement.id);
        </script>",
    );
    assert_eq!(said(&mut view), ["afhikln bcdegjmo", "b"]);
}

#[test]
fn a_dialog_and_a_shadow_host_pass_over_hidden_elements() {
    let mut view = load(
        "<!DOCTYPE html>
        <dialog id=p><button style='display:none'>x</button><a href=x id=q>q</a><button>y</button></dialog>
        <dialog id=r><button style='visibility:hidden'>x</button></dialog>
        <dialog id=s><button>x</button><button id=t autofocus>t</button></dialog>
        <div id=host></div><script>
        const root=host.attachShadow({mode:'open',delegatesFocus:true});
        root.innerHTML='<button style=\"display:none\">x</button>'
            +'<button autofocus style=\"visibility:hidden\">y</button><button id=u>u</button>';
        host.focus();console.log(document.activeElement.id+' '+root.activeElement.id);
        for(const d of [p,r,s]){d.showModal();console.log(document.activeElement.id);d.close()}
        </script>",
    );
    assert_eq!(said(&mut view), ["host u", "q", "r", "t"]);
}

#[test]
fn an_element_that_gets_hidden_loses_the_focus_at_the_next_update() {
    for change in [
        "a.style.display='none'",
        "a.style.visibility='hidden'",
        "box.style.contentVisibility='hidden'",
        "box.inert=true",
        "a.disabled=true",
        "det.open=false",
    ] {
        let mut view = load(
            "<!DOCTYPE html><details open id=det><summary>s</summary><div id=box><button id=a>a</button></div></details>
            <script>for(const t of ['blur','focusout'])
            a.addEventListener(t,()=>console.log(t+' '+document.activeElement.tagName));
            a.focus();</script>",
        );
        let now = Instant::now();
        view.pump(now);
        assert_eq!(view.focused_id().as_deref(), Some("a"));
        assert!(view.evaluate_script(&format!("{change};console.log(document.activeElement.id)")));
        for i in 1..4 {
            view.pump(now + Duration::from_millis(20 * i));
        }
        assert_eq!(
            said(&mut view),
            ["a", "blur BODY", "focusout BODY"],
            "{change}"
        );
        assert_eq!(view.focused_id(), None, "{change}");
    }
}

#[test]
fn the_same_in_the_document_of_a_frame() {
    let mut view = load(
        "<!DOCTYPE html><iframe srcdoc=\"<button id=a style='display:none'>a</button><button id=b>b</button>
        <script>a.focus();const first=document.activeElement.tagName;b.focus();
        console.log(first+' '+document.activeElement.id);
        setTimeout(()=>{b.style.display='none'},30)</script>\"></iframe>",
    );
    let now = Instant::now();
    for i in 0..20 {
        view.pump(now + Duration::from_millis(20 * i));
    }
    assert_eq!(said(&mut view), ["BODY b"]);
    assert_eq!(view.focused_id(), None);
}
