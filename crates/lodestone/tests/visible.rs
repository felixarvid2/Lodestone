//! `View::read_page`: the text and the controls a person sees, and points that reach them.

use lodestone::{
    AllowAll, Engine, EngineConfig, InputEvent, PageContent, PageControl, PointerButton, Url, View,
    ViewConfig,
};

fn view(html: &str) -> View {
    let mut view = Engine::new(EngineConfig::default()).create_view(
        ViewConfig {
            width: 400,
            height: 300,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    );
    let html = format!("<!DOCTYPE html><style>body{{margin:0}}</style>{html}");
    view.load_html(&html, Url::parse("https://example.test/dir/page").unwrap());
    view
}

fn lines(c: &PageContent) -> Vec<&str> {
    c.text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

fn named<'a>(c: &'a PageContent, name: &str) -> &'a PageControl {
    c.controls
        .iter()
        .find(|k| k.name == name)
        .unwrap_or_else(|| panic!("no {name}: {:?}", c.controls))
}

fn index(c: &PageContent, name: &str) -> usize {
    c.controls.iter().position(|k| k.name == name).unwrap()
}

fn click(v: &mut View, (x, y): (f32, f32)) {
    v.send_input(InputEvent::PointerMove { x, y });
    let (button, modifiers) = (PointerButton::Primary, Default::default());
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
fn text_follows_blocks_and_leaves_out_what_is_not_painted() {
    let mut v = view(
        "<h1>Big <b>title</b></h1>
         <p>One   two<br>three</p>
         <p style='display:none'>none</p><p style='visibility:hidden'>hidden</p>
         <p style='opacity:0'>clear <span style='opacity:0'>nested</span></p>
         <span style='opacity:0'>inline</span>
         <span style='position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0,0,0,0)'>reader</span>
         <div style='height:0;overflow:hidden'>folded</div>
         <table><tr><td>left</td><td>right</td></tr></table>",
    );
    let page = v.read_page(false);
    assert_eq!(
        lines(&page),
        ["Big title", "One two three", "left  right"],
        "{:?}",
        page.text
    );
    assert!(!page.truncated);
}

#[test]
fn text_behind_an_opaque_box_is_not_seen_and_under_a_clear_one_is() {
    let cover = |style: &str| {
        let mut v = view(&format!(
            "<p>under</p><div style='position:absolute;inset:0;{style}'></div>"
        ));
        v.read_page(false).text
    };
    assert_eq!(cover("background:white"), "");
    assert_eq!(cover("background:rgba(0,0,0,.5)"), "under");
    assert_eq!(cover(""), "under");
}

#[test]
fn the_viewport_and_the_whole_document() {
    let mut v = view("<p>top</p><div style='height:900px'></div><p>bottom</p><a href='x'>Far</a>");
    let seen = v.read_page(false);
    assert_eq!((lines(&seen), seen.controls.len()), (vec!["top"], 0));
    let all = v.read_page(true);
    assert_eq!(lines(&all), ["top", "bottom", "Far"]);
    let far = named(&all, "Far");
    assert!(far.rect.y > 900.0 && far.point.is_none());
    // Scrolling to it gives it a point, where a click follows the link.
    let at = index(&all, "Far");
    assert_eq!(v.control_point(at), None);
    assert!(v.reveal_control(at));
    let (x, y) = v.control_point(at).expect("in view");
    assert!(v.scroll_y() > 0.0 && y < 300.0);
    assert_eq!(
        v.hit_test(x, y).unwrap().link.unwrap().as_str(),
        "https://example.test/dir/x"
    );
    assert_eq!(lines(&v.read_page(false)), ["bottom", "Far"]);
}

#[test]
fn controls_have_the_names_and_states_a_person_reads() {
    let mut v = view(
        "<a href='/a'>Home <img alt='page' width=10 height=10></a> <a>no link</a>
         <button aria-label='Close dialog'>x</button> <button disabled>Off</button>
         <label for=u>User</label><input id=u value=ann>
         <label>Secret <input type=password value=pw required></label>
         <input placeholder='Search here'>
         <label><input type=checkbox checked> Stay</label>
         <select title=Size><option>S<option selected>M</select>
         <input type=submit><input type=hidden value=h>
         <div role=tab aria-selected=true tabindex=0>Tab one</div>
         <div style='cursor:pointer'>Own <span>handler</span></div>",
    );
    let c = v.read_page(false);
    let row = |k: &PageControl| {
        format!(
            "{} {:?} {} {}",
            k.role,
            k.name,
            k.value.as_deref().unwrap_or("-"),
            k.states.join(",")
        )
    };
    let rows: Vec<String> = c.controls.iter().map(row).collect();
    assert_eq!(
        rows,
        [
            "link \"Home page\" - ",
            "button \"Close dialog\" - ",
            "button \"Off\" - disabled",
            "textbox \"User\" ann ",
            "textbox \"Secret\" •• required",
            "textbox \"Search here\" - ",
            "checkbox \"Stay\" - checked",
            "combobox \"Size\" M ",
            "button \"Submit\" - ",
            "tab \"Tab one\" - selected",
            "clickable \"Own handler\" - ",
        ]
    );
    assert_eq!(named(&c, "Size").options, ["S", "M"]);
    assert_eq!(
        named(&c, "Home page").link.as_ref().unwrap().as_str(),
        "https://example.test/a"
    );
}

#[test]
fn a_click_at_the_point_of_a_control_uses_it() {
    let mut v = view(
        "<label>Name <input id=n></label>
         <label style='display:block'><input type=checkbox style='position:absolute;opacity:0'>
         <span>Accept</span></label>",
    );
    let c = v.read_page(false);
    let accept = named(&c, "Accept");
    assert_eq!(
        (accept.role.as_str(), &accept.states[..]),
        ("checkbox", &["unchecked"][..])
    );
    click(&mut v, accept.point.unwrap());
    click(&mut v, named(&c, "Name").point.unwrap());
    v.send_input(InputEvent::Text { text: "Bo".into() });
    let c = v.read_page(false);
    assert_eq!(named(&c, "Accept").states, ["checked"]);
    let name = named(&c, "Name");
    assert_eq!(name.value.as_deref(), Some("Bo"));
    assert_eq!(name.states, ["focused"]);
}

#[test]
fn a_covered_control_has_no_point_and_a_half_covered_one_has_one_beside() {
    let mut v = view(
        "<button style='position:absolute;left:0;top:0;width:200px;height:50px'>Half</button>
         <button style='position:absolute;left:0;top:100px;width:100px;height:50px'>Gone</button>
         <div style='position:absolute;left:50px;top:0;width:150px;height:300px'></div>
         <div style='position:absolute;left:0;top:100px;width:100px;height:50px'></div>",
    );
    let c = v.read_page(false);
    assert_eq!(c.controls.len(), 1, "{:?}", c.controls);
    assert!(named(&c, "Half").point.unwrap().0 < 50.0);
    let c = v.read_page(true);
    assert_eq!(named(&c, "Gone").point, None);
}

#[test]
fn transforms_and_scrolled_boxes_are_read_where_they_are_painted() {
    let mut v = view(
        "<style>.r{display:flex;width:400px;overflow:hidden}.r>*{flex:none;width:400px}</style>
         <div class=r><a href=1 style='transform:translateX(-400px)'>First</a>
         <a href=2 style='transform:translateX(-400px)'>Second</a></div>
         <div id=s style='height:40px;overflow:auto'><p>Aa</p><p>Bb</p><p>Cc</p><p>Dd</p></div>",
    );
    let c = v.read_page(false);
    assert_eq!(c.controls.len(), 1, "{:?}", c.controls);
    let (x, _) = named(&c, "Second").point.unwrap();
    assert!((0.0..400.0).contains(&x));
    assert_eq!(lines(&c), ["Second", "Aa"]);
    v.send_input(InputEvent::WheelAt {
        x: 20.0,
        y: 50.0,
        delta_x: 0.0,
        delta_y: 1000.0,
    });
    assert_eq!(lines(&v.read_page(false)), ["Second", "Dd"]);
}

#[test]
fn controls_scrolled_out_of_a_box_are_in_the_whole_page_and_can_be_clicked() {
    let list = |style: &str| {
        let items: String = (0..60)
            .map(|i| format!("<button style='display:block;height:20px'>Year {i}</button>"))
            .collect();
        format!("<div style='height:100px;width:200px;{style}'>{items}</div>")
    };
    let mut v = view(&list("overflow:auto"));
    assert_eq!(v.read_page(false).controls.len(), 5);
    let all = v.read_page(true);
    assert_eq!(all.controls.len(), 60);
    assert_eq!(lines(&all).len(), 5);
    let at = index(&all, "Year 50");
    assert_eq!(all.controls[at].point, None);
    assert!(v.reveal_control(at));
    let (_, y) = v.control_point(at).expect("scrolled in");
    assert!(y < 100.0, "{y}");
    // Those before the part in view are still there.
    let all = v.read_page(true);
    assert_eq!(all.controls.len(), 60);
    assert!(v.reveal_control(index(&all, "Year 0")));

    // A person cannot scroll to these.
    let gone = "<a href=x style='position:absolute;left:-900px'>Skip</a>";
    for html in [
        list("overflow:hidden"),
        format!("<div style='position:relative;height:50px;overflow:auto'>Text{gone}</div>"),
    ] {
        let all = view(&html).read_page(true);
        assert!(all.controls.len() <= 5, "{:?}", all.controls);
    }
    let closed = view(&list("overflow:auto;height:0")).read_page(true);
    assert!(closed.controls.is_empty());
}

#[test]
fn frames_are_read_with_their_address_and_clicked_through() {
    let mut v = view(
        "<p>outer</p><iframe style='border:5px solid;width:300px;height:100px' srcdoc=\"
         <body style='margin:0'><p>inner</p><div style='height:400px'></div>
         <label>Far <input type=checkbox></label>\"></iframe>",
    );
    let c = v.read_page(false);
    assert_eq!(lines(&c), ["outer", "[frame about:srcdoc]", "inner"]);
    assert!(c.controls.is_empty());
    let all = v.read_page(true);
    let at = index(&all, "Far");
    assert!(v.reveal_control(at));
    let point = v.control_point(at).expect("in view");
    click(&mut v, point);
    let c = v.read_page(false);
    let far = named(&c, "Far");
    assert!(far.states.contains(&"checked"), "{far:?}");
}

#[test]
fn a_menu_that_is_put_away_beside_the_page_is_not_read() {
    let mut v = view(
        "<div id=m style='position:fixed;top:0;right:0;width:200px;height:100%;overflow:auto;
         transform:translateX(100%)'>Menu <a href='x'>In the menu</a></div><p>Text</p>
         <div style='position:fixed;left:0;top:100px;width:90px;height:60px'>
         <a href='y'>Beside</a></div>
         <div style='position:fixed;left:0;top:0;width:0;height:0'><a href='z'
         style='position:absolute;top:50px'>Out</a></div><div style='height:900px'></div>",
    );
    let all = v.read_page(true);
    assert!(!all.text.contains("menu"), "{}", all.text);
    let names: Vec<&str> = all.controls.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Beside", "Out"]);
}

#[test]
fn a_control_that_a_bar_would_cover_is_shown_in_the_middle() {
    let mut v = view(
        "<div style='position:fixed;left:0;right:0;bottom:0;height:80px;background:white'>We use
         cookies</div><div style='height:900px'></div><a href='x'>Far</a><div style='height:900px'>",
    );
    let all = v.read_page(true);
    let at = index(&all, "Far");
    assert!(v.reveal_control(at));
    let (_, y) = v.control_point(at).expect("not behind the bar");
    assert!((130.0..170.0).contains(&y), "{y}");
}

#[test]
fn zoom_and_navigation_keep_the_indices_honest() {
    let mut v = view("<a href=x style='position:absolute;left:100px;top:50px'>Go</a>");
    v.set_zoom(2.0);
    let c = v.read_page(false);
    let (x, y) = named(&c, "Go").point.unwrap();
    assert!((100.0..150.0).contains(&x) && (50.0..80.0).contains(&y));
    v.load_html("<p>new", Url::parse("https://example.test/").unwrap());
    assert_eq!(v.control_point(0), None);
    assert!(!v.reveal_control(0));
    assert!(!v.reveal_control(9));
    assert_eq!(v.read_page(false).text, "new");
}

#[test]
fn the_result_is_bounded() {
    let mut v = view(&format!("<p>{}</p>", "<a href=x>link</a> ".repeat(1500)));
    let c = v.read_page(true);
    assert_eq!(c.controls.len(), lodestone::MAX_READ_CONTROLS);
    assert!(c.truncated);
    let long = "word ".repeat(100);
    let mut v = view(&format!("<button>{long}</button>"));
    let c = v.read_page(false);
    assert_eq!(c.controls[0].name.chars().count(), 201);
}
