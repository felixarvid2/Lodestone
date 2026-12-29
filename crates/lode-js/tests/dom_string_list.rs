//! `DOMStringList` and `location.ancestorOrigins` (HTML).

use std::{cell::RefCell, rc::Rc};

use lode_dom::NodeId;
use lode_js::dom::navigation::{Navigation, Position};
use lode_js::dom::windows::{Message, TargetOrigin, WindowId, WindowsHost};
use lode_js::{JsContext, Limits, Value};

fn big_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap();
}

/// A frame whose host says these are the ancestor origins, nearest first.
struct Host {
    origins: Vec<String>,
}

impl WindowsHost for Host {
    fn own(&self) -> WindowId {
        2
    }
    fn parent_of(&self, id: WindowId) -> Option<WindowId> {
        (id != 1).then_some(1)
    }
    fn top(&self) -> WindowId {
        1
    }
    fn length_of(&self, _: WindowId) -> usize {
        0
    }
    fn closed(&self, _: WindowId) -> bool {
        false
    }
    fn content_window(&self, _: NodeId) -> Option<WindowId> {
        None
    }
    fn post(&self, _: WindowId, _: TargetOrigin, _: Message) {}
    fn ancestor_origins(&self) -> Vec<String> {
        self.origins.clone()
    }
}

fn context(origins: Vec<String>) -> JsContext {
    let doc = lode_html::parse_document("<!doctype html><body>").document;
    let mut c = JsContext::new(Limits::default());
    c.attach_document(Rc::new(RefCell::new(doc))).unwrap();
    let position = Position {
        index: 0,
        length: 1,
        state: None,
        manual: false,
    };
    let nav = Navigation::new(
        url::Url::parse("https://frame.test/").unwrap(),
        position,
        |_, u| u.clone(),
        |_, _| true,
        |_, _, _| {},
    );
    c.attach_navigation(Rc::new(RefCell::new(nav))).unwrap();
    c.attach_windows(Rc::new(Host { origins })).unwrap();
    c
}

fn yes(c: &mut JsContext, src: &str) {
    assert_eq!(c.eval(src), Ok(Value::Bool(true)), "{src}");
}

fn is(c: &mut JsContext, src: &str, want: &str) {
    assert_eq!(c.eval(src), Ok(Value::String(want.into())), "{src}");
}

fn num(c: &mut JsContext, src: &str, want: f64) {
    assert_eq!(c.eval(src), Ok(Value::Number(want)), "{src}");
}

#[test]
fn dom_string_list_has_its_members_and_an_illegal_constructor() {
    big_stack(|| {
        let mut c = context(vec![]);
        is(
            &mut c,
            "(() => { try { new DOMStringList(); return 'no' } catch (e) { return e.name } })()",
            "TypeError",
        );
        is(
            &mut c,
            "typeof DOMStringList.prototype.item + ',' + typeof DOMStringList.prototype.contains",
            "function,function",
        );
        is(
            &mut c,
            "Object.prototype.toString.call(location.ancestorOrigins)",
            "[object DOMStringList]",
        );
        is(
            &mut c,
            "(() => { try { DOMStringList.prototype.item.call({}, 0); return 'no' } \
             catch (e) { return e.name } })()",
            "TypeError",
        );
        is(
            &mut c,
            "(() => { try { DOMStringList.prototype.contains.call({}, 'a'); return 'no' } \
             catch (e) { return e.name } })()",
            "TypeError",
        );
    });
}

#[test]
fn ancestor_origins_of_a_top_level_window_is_empty_and_cached() {
    big_stack(|| {
        let mut c = context(vec![]);
        yes(&mut c, "location.ancestorOrigins instanceof DOMStringList");
        yes(
            &mut c,
            "location.ancestorOrigins === location.ancestorOrigins",
        );
        yes(
            &mut c,
            "Object.getOwnPropertyDescriptor(Location.prototype, 'ancestorOrigins') \
             .get.call(location) === location.ancestorOrigins",
        );
        num(&mut c, "location.ancestorOrigins.length", 0.0);
        yes(&mut c, "location.ancestorOrigins.item(0) === null");
        yes(
            &mut c,
            "location.ancestorOrigins.contains('https://a.test') === false",
        );
        num(&mut c, "[...location.ancestorOrigins].length", 0.0);
        is(
            &mut c,
            "(() => { try { location.ancestorOrigins.item(); return 'no' } \
             catch (e) { return e.name } })()",
            "TypeError",
        );
        is(
            &mut c,
            "(() => { try { location.ancestorOrigins.contains(); return 'no' } \
             catch (e) { return e.name } })()",
            "TypeError",
        );
        is(
            &mut c,
            "(() => { try { Object.getOwnPropertyDescriptor(Location.prototype, \
             'ancestorOrigins').get.call({}); return 'no' } catch (e) { return e.name } })()",
            "TypeError",
        );
    });
}

#[test]
fn ancestor_origins_lists_the_nearest_ancestors_first_and_keeps_at_most_256() {
    big_stack(|| {
        let origins: Vec<String> = (0..300).map(|i| format!("https://a{i}.test")).collect();
        let mut c = context(origins);
        num(&mut c, "location.ancestorOrigins.length", 256.0);
        is(
            &mut c,
            "location.ancestorOrigins.item(0)",
            "https://a0.test",
        );
        is(&mut c, "location.ancestorOrigins[0]", "https://a0.test");
        is(
            &mut c,
            "location.ancestorOrigins.item(255)",
            "https://a255.test",
        );
        yes(&mut c, "location.ancestorOrigins.item(256) === null");
        yes(&mut c, "location.ancestorOrigins.item(-1) === null");
        yes(
            &mut c,
            "location.ancestorOrigins.contains('https://a255.test')",
        );
        yes(
            &mut c,
            "location.ancestorOrigins.contains('https://a256.test') === false",
        );
        yes(
            &mut c,
            "location.ancestorOrigins === location.ancestorOrigins",
        );
        num(
            &mut c,
            "Object.keys(location.ancestorOrigins).length",
            256.0,
        );
        is(
            &mut c,
            "Object.getOwnPropertyDescriptor(location.ancestorOrigins, '0').value",
            "https://a0.test",
        );
        num(&mut c, "[...location.ancestorOrigins].length", 256.0);
        is(
            &mut c,
            "[...location.ancestorOrigins][255]",
            "https://a255.test",
        );
        is(
            &mut c,
            "(() => { const it = location.ancestorOrigins[Symbol.iterator](); \
             return it.next().value + ',' + it.next().value })()",
            "https://a0.test,https://a1.test",
        );
        is(
            &mut c,
            "(() => { try { location.ancestorOrigins.contains(Symbol()); return 'no' } \
             catch (e) { return e.name } })()",
            "TypeError",
        );
    });
}
