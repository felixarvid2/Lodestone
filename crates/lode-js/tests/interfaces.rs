//! The element and event interfaces of the platform, their plain reflecting attributes and the
//! small legacy members of `window`, `document` and the form elements.

use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn run(html: &'static str, test: impl FnOnce(&mut JsContext) + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let doc = lode_html::parse_document(html).document;
            let mut c = JsContext::new(Limits::default());
            c.attach_document(Rc::new(RefCell::new(doc))).unwrap();
            c.eval(
                "const $ = s => document.querySelector(s), make = t => document.createElement(t)",
            )
            .unwrap();
            test(&mut c);
        })
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e));
}

#[track_caller]
fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(
        c.eval(&format!("String({src})")),
        Ok(Value::String(want.into())),
        "{src}"
    );
}

#[test]
fn every_html_element_has_its_own_interface() {
    run("<!DOCTYPE html><body>", |c| {
        for (tags, interface) in [
            ("div", "Div"),
            ("p", "Paragraph"),
            ("span", "Span"),
            ("h1 h6", "Heading"),
            ("ul", "UList"),
            ("li", "LI"),
            ("pre listing", "Pre"),
            ("ins del", "Mod"),
            ("q blockquote", "Quote"),
            ("body", "Body"),
            ("html", "Html"),
            ("br", "BR"),
            ("label", "Label"),
            ("td th", "TableCell"),
            ("col colgroup", "TableCol"),
            ("thead tbody tfoot", "TableSection"),
            ("a", "Anchor"),
            ("input", "Input"),
            ("nosuch", "Unknown"),
        ] {
            for tag in tags.split(' ') {
                is(
                    c,
                    &format!(
                        "(e => Object.getPrototypeOf(e) === HTML{interface}Element.prototype \
                           && e instanceof HTMLElement && e.constructor.name)(make('{tag}'))"
                    ),
                    &format!("HTML{interface}Element"),
                );
            }
        }
        // Without an interface of their own.
        is(c, "make('section').constructor.name", "HTMLElement");
        is(
            c,
            "(() => { try { new HTMLDivElement() } catch (e) { return e.name } })()",
            "TypeError",
        );
        is(c, "make('div') instanceof HTMLSpanElement", "false");
    });
}

#[test]
fn a_custom_element_can_extend_the_generic_class_and_the_built_in_ones_follow_it() {
    run("<!DOCTYPE html><body><x-a></x-a>", |c| {
        is(
            c,
            "(class A extends HTMLElement {}, customElements.define('x-a', class extends HTMLElement { hi() { return 'hi' } }), \
              $('x-a').hi() + (Object.getPrototypeOf(HTMLDivElement) === HTMLElement) \
              + (Object.getPrototypeOf(HTMLDivElement.prototype) === HTMLElement.prototype))",
            "hitruetrue",
        );
        is(
            c,
            "(HTMLElement.prototype.mark = 1, make('div').mark + make('a').mark + make('td').mark)",
            "3",
        );
    });
}

#[test]
fn svg_elements_have_their_interfaces() {
    run(
        "<!DOCTYPE html><body><svg><g><path></path><linearGradient></linearGradient><nosuch></nosuch></g></svg>",
        |c| {
            for (tag, chain) in [
                ("svg", "SVGSVGElement,SVGGraphicsElement,SVGElement,Element"),
                ("g", "SVGGElement,SVGGraphicsElement,SVGElement,Element"),
                (
                    "path",
                    "SVGPathElement,SVGGeometryElement,SVGGraphicsElement,SVGElement",
                ),
                (
                    "linearGradient",
                    "SVGLinearGradientElement,SVGGradientElement,SVGElement,Element",
                ),
                ("nosuch", "SVGElement,Element,Node,EventTarget"),
            ] {
                is(
                    c,
                    &format!(
                        "(() => {{ const r = []; for (let p = Object.getPrototypeOf($('{tag}')); r.length < 4; \
                           p = Object.getPrototypeOf(p)) r.push(p.constructor.name); return r }})()"
                    ),
                    chain,
                );
            }
            is(
                c,
                "(() => { let n = 0; const g = $('g'); g.onclick = () => n++; g.dispatchEvent(new Event('click')); return n })()",
                "1",
            );
        },
    );
}

#[test]
fn plain_attributes_reflect_by_their_kind() {
    run("<!DOCTYPE html><body>", |c| {
        c.eval("const o = make('ol'), l = make('label'), f = make('iframe'), m = make('form'), col = make('col')")
            .unwrap();
        // Text.
        is(c, "l.htmlFor + '|'", "|");
        is(
            c,
            "(l.htmlFor = 'x', l.getAttribute('for') + l.htmlFor)",
            "xx",
        );
        // Boolean.
        is(
            c,
            "(o.reversed = true, [o.reversed, o.getAttribute('reversed') === '', (o.reversed = false, o.hasAttribute('reversed'))])",
            "true,true,false",
        );
        // Numbers, with their defaults.
        is(
            c,
            "[o.start, (o.start = -4, o.getAttribute('start')), (o.setAttribute('start', '7x'), o.start), \
              (o.setAttribute('start', 'x'), o.start)]",
            "1,-4,7,1",
        );
        is(
            c,
            "[col.span, (col.setAttribute('span', '0'), col.span), (col.span = 3, col.span)]",
            "1,1,3",
        );
        is(c, "(col.span = 0, col.span)", "1");
        // Keywords: canonical, case-insensitive, with the values for missing and unknown text.
        is(
            c,
            "[m.method, (m.method = 'POST', m.method), (m.method = 'nope', m.method), m.getAttribute('method')]",
            "get,post,get,nope",
        );
        is(
            c,
            "[f.loading, (f.loading = 'LAZY', f.loading), f.referrerPolicy + '|']",
            "eager,lazy,|",
        );
        is(
            c,
            "(() => { try { Object.getOwnPropertyDescriptor(HTMLOListElement.prototype, 'start').get.call(l) } catch (e) { return e.name } })()",
            "TypeError",
        );
    });
}

#[test]
fn records_of_events_have_their_members() {
    run("<!DOCTYPE html><body>", |c| {
        for (src, want) in [
            ("new PopStateEvent('popstate', {state: 4}).state", "4"),
            ("new PopStateEvent('popstate').state", "null"),
            (
                "(e => [e.oldURL, e.newURL])(new HashChangeEvent('hashchange', {oldURL: 'a', newURL: 'b'}))",
                "a,b",
            ),
            (
                "new PageTransitionEvent('pageshow', {persisted: 1}).persisted",
                "true",
            ),
            (
                "(e => [e.key, e.newValue, e.oldValue, e.url])(new StorageEvent('storage', {key: 'k', newValue: 'v'}))",
                "k,v,,",
            ),
            (
                "(e => [e.wasClean, e.code, e.reason])(new CloseEvent('close', {wasClean: true, code: 1000, reason: 'r'}))",
                "true,1000,r",
            ),
            ("new PopStateEvent('x') instanceof Event", "true"),
            (
                "Object.prototype.toString.call(new HashChangeEvent('x'))",
                "[object HashChangeEvent]",
            ),
            (
                "document.createEvent('HashChangeEvent') instanceof HashChangeEvent",
                "true",
            ),
            (
                "(e => [e.which, e.fromElement, e.toElement])(new MouseEvent('click', {button: 2}))",
                "3,,",
            ),
            ("new KeyboardEvent('keydown', {keyCode: 13}).which", "13"),
            (
                "(e => [e.wheelDelta, e.wheelDeltaX, e.wheelDeltaY])(new WheelEvent('wheel', {deltaX: 10, deltaY: 100}))",
                "-120,-12,-120",
            ),
            (
                "new PointerEvent('pointermove').getCoalescedEvents().length",
                "0",
            ),
        ] {
            is(c, src, want);
        }
    });
}

// The answers are Chromium's.
#[test]
fn older_members_of_events_documents_and_templates() {
    run(
        "<!DOCTYPE html><body bgcolor=red text='#123'><p>x</p>",
        |c| {
            for (src, want) in [
                (
                    "(e => { const r = [e instanceof BeforeUnloadEvent, e.returnValue === '']; \
                  e.initEvent('beforeunload', false, true); e.returnValue = 'x'; \
                  return [...r, e.returnValue, e.defaultPrevented] })(document.createEvent('BeforeUnloadEvent'))",
                    "true,true,x,false",
                ),
                (
                    "(a => [a.name, a.prefix, a.localName, a.namespaceURI, a.value === ''])(document.createAttributeNS('urn:x', 'a:B'))",
                    "a:B,a,B,urn:x,true",
                ),
                (
                    "['a:b', 'xml:c'].map(n => { try { document.createAttributeNS(null, n) } catch (e) { return e.name } })",
                    "NamespaceError,NamespaceError",
                ),
                (
                    "[document.bgColor, document.fgColor, document.linkColor === '']",
                    "red,#123,true",
                ),
                (
                    "(document.bgColor = 'blue', document.fgColor = null, document.body.cloneNode().outerHTML)",
                    "<body bgcolor=\"blue\" text=\"\"></body>",
                ),
                (
                    "(s => { const r = [s.addRule('a', 'color:red'), s.addRule('b', 'color:blue', 0), \
                  [...s.cssRules].map(x => x.cssText).join('')]; s.removeRule(); \
                  return [...r, s.cssRules.length, s.ownerRule === null, s.parentStyleSheet === null] })(new CSSStyleSheet)",
                    "-1,-1,b { color: blue; }a { color: red; },1,true,true",
                ),
                (
                    "[document.applets.length, document.applets instanceof HTMLCollection]",
                    "0,true",
                ),
                (
                    "(t => { t.shadowRootMode = 'OPEN'; t.shadowRootClonable = true; \
                  return [t.outerHTML, t.shadowRootMode, t.shadowRootDelegatesFocus] })(make('template'))",
                    "<template shadowrootmode=\"OPEN\" shadowrootclonable=\"\"></template>,open,false",
                ),
            ] {
                is(c, src, want);
            }
        },
    );
}

#[test]
fn a_pen_has_a_tilt_and_the_angles_of_it() {
    run("<!DOCTYPE html><body>", |c| {
        for (init, want) in [
            ("{}", "1.5708,0.0000,0,0"),
            ("{tiltX: 30}", "1.0472,0.0000,30,0"),
            ("{tiltY: -20}", "1.2217,4.7124,0,-20"),
            ("{tiltX: 20, tiltY: 45}", "0.7543,1.2217,20,45"),
            ("{tiltX: -90, tiltY: 10}", "0.0000,0.0000,-90,10"),
            (
                "{altitudeAngle: .5, azimuthAngle: 1}",
                "0.5000,1.0000,45,57",
            ),
            (
                "{altitudeAngle: 0, azimuthAngle: 4}",
                "0.0000,4.0000,-90,-90",
            ),
            ("{azimuthAngle: 2}", "1.5708,2.0000,0,0"),
            ("{tiltX: 5, altitudeAngle: .3}", "0.3000,0.0000,5,0"),
        ] {
            is(
                c,
                &format!(
                    "(e => [e.altitudeAngle.toFixed(4), e.azimuthAngle.toFixed(4), e.tiltX, e.tiltY])(new PointerEvent('x', {init}))"
                ),
                want,
            );
        }
    });
}

#[test]
fn window_event_is_the_running_event() {
    run("<!DOCTYPE html><body><p>x</p><div></div>", |c| {
        is(
            c,
            "(() => { const r = [window.event]; const p = $('p'); \
               p.addEventListener('outer', e => { r.push(event === e); \
                 p.dispatchEvent(new Event('inner')); r.push(event === e) }); \
               p.addEventListener('inner', e => r.push(event.type)); \
               p.dispatchEvent(new Event('outer')); r.push(window.event); return r })()",
            ",true,inner,true,",
        );
        // Not for a listener inside a shadow tree.
        is(
            c,
            "(() => { const r = [], s = $('div').attachShadow({mode: 'open'}); s.innerHTML = '<b></b>'; \
               s.firstChild.addEventListener('e', () => r.push(typeof event)); \
               $('div').addEventListener('e', () => r.push(typeof event)); \
               s.firstChild.dispatchEvent(new Event('e', {bubbles: true, composed: true})); return r })()",
            "undefined,object",
        );
        // A page's own `event` wins.
        is(c, "(window.event = 5, event)", "5");
    });
}

#[test]
fn window_answers_for_a_page_nobody_opened() {
    run("<!DOCTYPE html><body>", |c| {
        for (src, want) in [
            (
                "[closed, opener, frameElement, crossOriginIsolated]",
                "false,,,false",
            ),
            ("[screenX, screenY, outerWidth === innerWidth]", "0,0,true"),
            ("clientInformation === navigator", "true"),
            (
                "[locationbar.visible, toolbar instanceof BarProp]",
                "true,true",
            ),
            ("(status = 4, typeof status + status)", "string4"),
            (
                "(focus(), blur(), stop(), moveTo(1, 2), close(), closed)",
                "false",
            ),
            ("(opener = 'mine', opener)", "mine"),
            (
                "webkitURL === URL && WebKitMutationObserver === MutationObserver",
                "true",
            ),
            (
                "(() => { try { new BarProp } catch (e) { return e.name } })()",
                "TypeError",
            ),
            // Without a host that navigates, no window opens.
            (
                "(() => { try { return open('https://a.test/') } catch (e) { return e.name } })()",
                "null",
            ),
        ] {
            is(c, src, want);
        }
    });
}

#[test]
fn document_answers() {
    run("<!DOCTYPE html><body><svg></svg>", |c| {
        for (src, want) in [
            (
                "document.scrollingElement === document.documentElement",
                "true",
            ),
            (
                "[document.prerendering, document.wasDiscarded, document.designMode]",
                "false,false,off",
            ),
            ("document.rootElement", "null"),
            (
                "[document.queryCommandSupported('copy'), document.queryCommandSupported('bold')]",
                "true,false",
            ),
            ("$('body').webkitMatchesSelector('html > body')", "true"),
            // The document is loaded: there is no place to write at, and it is not replaced.
            (
                "(document.write('<p>x'), document.writeln('y'), document.close(), document.body.childNodes.length)",
                "1",
            ),
            ("document.open() === document", "true"),
        ] {
            is(c, src, want);
        }
    });
    run("<body>", |c| {
        is(c, "document.scrollingElement === document.body", "true");
    });
}

#[test]
fn labels_and_the_rest_of_the_form_members() {
    run(
        "<!DOCTYPE html><body><form id=f><label id=a for=i>A</label><label id=b><b><input id=j></b></label>\
         <label id=c for=nosuch><input></label><label id=d for=h>H</label><input type=hidden id=h>\
         <fieldset id=s><legend>L</legend><input id=i list=dl width=30><select></select><output id=o>1</output></fieldset></form>\
         <datalist id=dl></datalist><map><area><area></map><object></object><iframe></iframe><base href='/x/'><title>T</title>",
        |c| {
            for (src, want) in [
                (
                    "[$('#a').control.id, $('#b').control.id, $('#c').control, $('#d').control]",
                    "i,j,,",
                ),
                (
                    "[$('#a').form.id, $('#c').form, $('legend').form.id]",
                    "f,,f",
                ),
                (
                    "[$('#s').type, $('#s').elements.length, $('#s').elements instanceof HTMLCollection]",
                    "fieldset,3,true",
                ),
                (
                    "[$('#i').list.id, $('#j').list, $('#i').width, ($('#i').height = 9, $('#i').getAttribute('height'))]",
                    "dl,,30,9",
                ),
                (
                    "[$('map').areas.length, $('object').contentDocument, $('iframe').contentDocument]",
                    "2,,",
                ),
                (
                    "[$('title').text, ($('title').text = 'U', document.title)]",
                    "T,U",
                ),
                ("$('#o').labels.length", "0"),
                (
                    "[HTMLScriptElement.supports('module'), HTMLScriptElement.supports('speculationrules')]",
                    "true,false",
                ),
            ] {
                is(c, src, want);
            }
        },
    );
}

#[test]
fn indeterminate_is_a_state_of_a_checkbox() {
    run(
        "<!DOCTYPE html><body><input type=checkbox><input type=text>",
        |c| {
            is(
                c,
                "(() => { const i = $('input'), m = () => i.matches(':indeterminate'); \
               const r = [i.indeterminate, m()]; i.indeterminate = true; r.push(i.indeterminate, m(), i.checked); \
               i.indeterminate = 0; r.push(i.indeterminate, m()); return r })()",
                "false,false,true,true,false,false,false",
            );
            is(
                c,
                "(i => (i.indeterminate = true, i.matches(':indeterminate')))($('[type=text]'))",
                "false",
            );
        },
    );
}

#[test]
fn inner_text_without_a_layout_is_the_text_and_its_setter_makes_breaks() {
    run(
        "<!DOCTYPE html><body><p>a<b>b</b></p><script id=s></script>",
        |c| {
            is(c, "$('p').innerText", "ab");
            is(
                c,
                "($('p').innerText = 'x\\n<i>&\\r\\ny', $('p').innerHTML)",
                "x<br>&lt;i&gt;&amp;<br>y",
            );
            is(
                c,
                "($('p').innerText = null, $('p').childNodes.length)",
                "0",
            );
            is(
                c,
                "($('#s').innerText = 'a\\nb', $('#s').childNodes.length)",
                "1",
            );
        },
    );
}

#[test]
fn platform_objects_name_their_interface() {
    run("<!DOCTYPE html><body><p>x</p><svg></svg>", |c| {
        for (src, want) in [
            ("$('p')", "HTMLParagraphElement"),
            ("$('svg')", "SVGSVGElement"),
            ("make('section')", "HTMLElement"),
            ("$('p').firstChild", "Text"),
            ("document", "HTMLDocument"),
            ("window", "Window"),
            ("new Event('x')", "Event"),
            ("new MouseEvent('x')", "MouseEvent"),
            ("document.querySelectorAll('p')", "NodeList"),
            ("document.body.children", "HTMLCollection"),
            ("$('p').classList", "DOMTokenList"),
            ("$('p').attributes", "NamedNodeMap"),
            ("$('p').style", "CSSStyleDeclaration"),
            ("$('p').dataset", "DOMStringMap"),
            ("navigator", "Navigator"),
            ("new URL('https://a.test/')", "URL"),
            ("new Blob([])", "Blob"),
            ("new AbortController().signal", "AbortSignal"),
            ("new DOMMatrix()", "DOMMatrix"),
            ("new DOMException('x')", "DOMException"),
            ("new Uint8Array(1)", "Uint8Array"),
            ("[]", "Array"),
            ("new Date()", "Date"),
            ("new TypeError()", "Error"),
            ("{}", "Object"),
        ] {
            is(
                c,
                &format!("Object.prototype.toString.call({src})"),
                &format!("[object {want}]"),
            );
        }
        is(c, "`${$('p')}`", "[object HTMLParagraphElement]");
        is(
            c,
            "Object.getOwnPropertyDescriptor(Node.prototype, Symbol.toStringTag).configurable",
            "true",
        );
    });
}

#[test]
fn navigator_says_what_every_browser_says() {
    run("<!DOCTYPE html><body>", |c| {
        for (src, want) in [
            (
                "[navigator.product, navigator.productSub, navigator.appCodeName, navigator.vendorSub]",
                "Gecko,20030107,Mozilla,",
            ),
            (
                "[crypto instanceof Crypto, Object.prototype.toString.call(crypto)]",
                "true,[object Crypto]",
            ),
            (
                "(() => { try { new Crypto() } catch (e) { return e.name } })()",
                "TypeError",
            ),
            (
                "crypto.getRandomValues(new Uint8Array(4)).length + crypto.randomUUID().length",
                "40",
            ),
            (
                "[navigator.plugins.length, navigator.mimeTypes.length, navigator.plugins.namedItem('x'), navigator.plugins[0]]",
                "0,0,,",
            ),
            (
                "[navigator.plugins, navigator.mimeTypes].map(x => Object.prototype.toString.call(x))",
                "[object PluginArray],[object MimeTypeArray]",
            ),
            (
                "[...navigator.plugins].length + Array.from(navigator.mimeTypes).length",
                "0",
            ),
            (
                "[navigator.javaEnabled(), navigator.pdfViewerEnabled, navigator.doNotTrack]",
                "false,false,",
            ),
            (
                "(() => { try { new PluginArray } catch (e) { return e.name } })()",
                "TypeError",
            ),
            // Without a host there is no cookie jar.
            ("navigator.cookieEnabled", "false"),
            // Only Firefox shows pages this one.
            ("typeof InternalError", "undefined"),
            // Shared memory takes a page that is isolated from other origins.
            (
                "[typeof SharedArrayBuffer, typeof Atomics, crossOriginIsolated]",
                "undefined,object,false",
            ),
            (
                "typeof Document.prototype.hasStorageAccess + document.requestStorageAccess.name",
                "functionrequestStorageAccess",
            ),
        ] {
            is(c, src, want);
        }
    });
}

#[test]
fn observer_entries_have_interfaces_and_media_and_transition_events_have_handlers() {
    run("<!DOCTYPE html><body>", |c| {
        // The usual feature test; without it a page loads a polyfill.
        is(
            c,
            "'IntersectionObserverEntry' in window && 'intersectionRatio' in IntersectionObserverEntry.prototype",
            "true",
        );
        is(
            c,
            "(() => { const r = { x: 1, y: 2, width: 3, height: 4 }, e = new IntersectionObserverEntry({ time: 5, rootBounds: null, \
             boundingClientRect: r, intersectionRect: r, isIntersecting: true, intersectionRatio: .5, target: document.body }); \
             return [e.time, e.rootBounds, e.boundingClientRect.right, e.isIntersecting, e.intersectionRatio, e.target === document.body, e] })()",
            "5,,4,true,0.5,true,[object IntersectionObserverEntry]",
        );
        for name in ["ResizeObserverEntry", "ResizeObserverSize"] {
            is(
                c,
                &format!(
                    "(() => {{ try {{ new {name}() }} catch (e) {{ return e.name + {name}.length }} }})()"
                ),
                "TypeError0",
            );
        }
        is(
            c,
            "['transitionend', 'play', 'progress', 'canplay', 'abort'].map(t => { const e = make('div'); let n = 0; \
             e['on' + t] = () => n++; e.dispatchEvent(new Event(t)); return n })",
            "1,1,1,1,1",
        );
    });
}

#[test]
fn recursion_through_the_dom_stops_before_the_native_stack_ends() {
    // 64 MiB is a worker's stack; a page has more.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            for f in [
                "const e = document.body, f = () => e.dispatchEvent(new Event('x')); e.addEventListener('x', f)",
                "const e = document.body, f = () => e.dispatchEvent(new Event('click')); e.onclick = f",
                "const f = () => { const b = document.createElement('button'); b.onclick = f; b.click() }",
                "const f = () => document.body.appendChild(document.createElement('x-a')); \
                 customElements.define('x-a', class extends HTMLElement { connectedCallback() { f() } })",
                "customElements.define('x-b', class extends HTMLElement { constructor() { super(); f() } }); \
                 function f() { document.createElement('x-b') }",
                "customElements.define('x-c', class extends HTMLElement { static observedAttributes = ['a']; \
                 attributeChangedCallback() { this.setAttribute('a', 1) } }); \
                 const e = document.createElement('x-c'), f = () => e.setAttribute('a', 1)",
                "const f = () => document.createTreeWalker(document, 1, f).nextNode()",
                "const f = () => { document.body.textContent = { toString: f } }",
                "const f = () => customElements.define('x-d', class extends HTMLElement { \
                 static get observedAttributes() { return f() } })",
                "const f = () => document.querySelectorAll('body').forEach(f)",
                "const c = new AbortController(), f = () => { const c = new AbortController(); \
                 c.signal.onabort = f; c.abort() }",
            ] {
                let doc = lode_html::parse_document("<!DOCTYPE html><body>").document;
                let mut c = JsContext::new(Limits::default());
                c.attach_document(Rc::new(RefCell::new(doc))).unwrap();
                // An error in a listener is reported, not thrown: what matters is that this returns.
                let _ = c.eval(&format!("{f}; f()"));
                assert_eq!(c.eval("2"), Ok(Value::Number(2.0)), "{f}");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn marquee_members_and_svg_document_members() {
    run(
        "<!DOCTYPE html><body><marquee id=m></marquee><embed><object></object><iframe></iframe>",
        |c| {
            for (src, want) in [
                ("$('#m').loop", "-1"),
                ("($('#m').setAttribute('loop','a'), $('#m').loop)", "-1"),
                ("($('#m').setAttribute('loop','0'), $('#m').loop)", "-1"),
                ("($('#m').setAttribute('loop','-2'), $('#m').loop)", "-1"),
                ("($('#m').setAttribute('loop','2'), $('#m').loop)", "2"),
                ("($('#m').setAttribute('loop',' +7x'), $('#m').loop)", "7"),
                (
                    "($('#m').removeAttribute('loop'), $('#m').loop = -2, $('#m').hasAttribute('loop'))",
                    "false",
                ),
                ("($('#m').loop = 0, $('#m').hasAttribute('loop'))", "false"),
                (
                    "($('#m').loop = 3, [$('#m').getAttribute('loop'), $('#m').loop])",
                    "3,3",
                ),
                ("($('#m').loop = 0, $('#m').loop)", "3"),
                (
                    "($('#m').setAttribute('loop','0'), ($('#m').loop = -1, $('#m').getAttribute('loop')))",
                    "0",
                ),
                ("($('#m').loop = 4, $('#m').getAttribute('loop'))", "4"),
                ("($('#m').loop = 1.9, $('#m').getAttribute('loop'))", "1"),
                (
                    "($('#m').loop = -1, [$('#m').getAttribute('loop'), $('#m').loop])",
                    "-1,-1",
                ),
                ("($('#m').loop = -7, $('#m').getAttribute('loop'))", "-1"),
                (
                    "[typeof $('#m').start, typeof $('#m').stop, $('#m').start(), $('#m').stop()].join()",
                    "function,function,,",
                ),
                (
                    "(() => { const f = make('frame'); return [typeof f.contentWindow,                    typeof f.contentDocument, f.contentWindow, f.contentDocument].join() })()",
                    "object,object,,",
                ),
                (
                    "[$('embed').getSVGDocument(), $('object').getSVGDocument(), $('iframe').getSVGDocument()]                    .every(x => x === null)",
                    "true",
                ),
                (
                    "['HTMLEmbedElement','HTMLObjectElement','HTMLIFrameElement'].map(n => {                    try { window[n].prototype.getSVGDocument.call(document.body); return 'no' }                    catch (e) { return e.name } }).join()",
                    "TypeError,TypeError,TypeError",
                ),
                (
                    "['contentDocument','contentWindow'].map(n => {                    try { Object.getOwnPropertyDescriptor(HTMLFrameElement.prototype, n).get.call(document.body);                    return 'no' } catch (e) { return e.name } }).join()",
                    "TypeError,TypeError",
                ),
                (
                    "['start','stop'].map(n => { try { HTMLMarqueeElement.prototype[n].call(document.body);                    return 'no' } catch (e) { return e.name } }).join()",
                    "TypeError,TypeError",
                ),
                (
                    "(() => { const d = Object.getOwnPropertyDescriptor(HTMLMarqueeElement.prototype, 'loop');                    return [(() => { try { d.get.call(document.body); return 'no' } catch (e) { return e.name } })(),                    (() => { try { d.set.call(document.body, 1); return 'no' } catch (e) { return e.name } })()].join() })()",
                    "TypeError,TypeError",
                ),
                (
                    "(() => { const d = Object.getOwnPropertyDescriptor(HTMLMarqueeElement.prototype, 'loop');                    try { d.set.call($('#m')); return 'no' } catch (e) { return e.name } })()",
                    "TypeError",
                ),
            ] {
                is(c, src, want);
            }
        },
    );
}
