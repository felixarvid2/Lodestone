//! `<img loading=lazy>`: what is requested, when, and what waits for it. What the scripts see
//! was checked against Chromium.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lodestone::{
    AllowAll, CancelToken, Engine, EngineConfig, FetchError, FetchRequest, FetchResponse, Fetcher,
    InputEvent, View, ViewConfig, ViewEvent, ViewServices,
};

/// Answers every image with a 4x4 PNG and notes its path; those with `slow` in them wait for
/// `open`.
struct Images {
    png: Vec<u8>,
    asked: Mutex<Vec<String>>,
    open: AtomicBool,
}

impl Fetcher for Images {
    fn fetch(
        &self,
        request: &FetchRequest,
        cancel: &CancelToken,
    ) -> Result<FetchResponse, FetchError> {
        let path = request.url.path().trim_start_matches('/').to_owned();
        self.asked.lock().unwrap().push(path.clone());
        while path.contains("slow") && !self.open.load(Ordering::SeqCst) && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        let mock = lode_net::MockFetcher::new();
        let url = request.url.as_str();
        mock.respond(url, 200, &[("Content-Type", "image/png")], &self.png);
        mock.fetch(request, cancel)
    }
}

struct Page {
    view: View,
    images: Arc<Images>,
    console: Vec<String>,
    finished: bool,
}

impl Page {
    /// A page in a view of 400 x 300.
    fn new(html: &str, scripting: bool) -> Self {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255; 64]).unwrap();
        writer.finish().unwrap();
        let images = Arc::new(Images {
            png,
            asked: Mutex::default(),
            open: AtomicBool::new(false),
        });
        let engine = Engine::new(EngineConfig {
            scripting,
            ..Default::default()
        });
        let mut view = engine.create_view_with(
            ViewConfig {
                width: 400,
                height: 300,
                scale_factor: 1.0,
            },
            ViewServices {
                delegate: Box::new(AllowAll),
                fetcher: Some(images.clone()),
                policy: None,
            },
        );
        view.load_html(
            &format!("<!DOCTYPE html><body style='margin:0'>{html}"),
            "https://example.test/".parse().unwrap(),
        );
        let mut page = Self {
            view,
            images,
            console: Vec::new(),
            finished: false,
        };
        page.pump();
        page
    }

    /// Pumps until nothing has been loading for a little while.
    fn pump(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        let mut quiet = 0;
        while quiet < 20 && Instant::now() < end {
            self.view.pump(Instant::now());
            for event in self.view.drain_events() {
                match event {
                    ViewEvent::Console { message, .. } | ViewEvent::ScriptError { message } => {
                        self.console.push(message);
                    }
                    ViewEvent::LoadFinished { .. } => self.finished = true,
                    _ => {}
                }
            }
            let stuck = !self.images.open.load(Ordering::SeqCst)
                && self.asked().iter().any(|a| a.contains("slow"));
            let busy = self.view.pending_subresources() > 0 && !stuck;
            quiet = if busy { 0 } else { quiet + 1 };
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn run(&mut self, script: &str) {
        self.view.evaluate_script(script);
        self.pump();
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = self.images.asked.lock().unwrap().clone();
        asked.sort();
        asked
    }

    fn scroll_to(&mut self, y: f32) {
        self.view.scroll_page_to(y);
        self.pump();
    }
}

const TALL: &str = "<div style='height:5000px'></div>";

#[test]
fn a_lazy_image_loads_when_it_comes_near() {
    let mut page = Page::new(
        &format!("<img src=top loading=lazy>{TALL}<img src=low loading=LAZY><img src=eager>"),
        true,
    );
    assert_eq!(page.asked(), ["eager", "top"]);
    page.scroll_to(3000.0);
    assert_eq!(page.asked(), ["eager", "top"]);
    page.scroll_to(3600.0);
    assert_eq!(page.asked(), ["eager", "low", "top"]);
}

#[test]
fn without_scripting_every_image_loads() {
    let page = Page::new(&format!("{TALL}<img src=low loading=lazy>"), false);
    assert_eq!(page.asked(), ["low"]);
}

#[test]
fn a_lazy_auto_sizes_image_loads_the_candidate_for_its_width() {
    // The viewport is 400px wide (100vw); the image is 100px wide, so `sizes=auto` gives
    // densities 100/100 = 1 and 400/100 = 4: only s.png is chosen and requested.
    let page = Page::new(
        "<img srcset='s.png 100w, l.png 400w' sizes=auto width=100 height=100 loading=lazy>",
        true,
    );
    assert_eq!(page.asked(), ["s.png"]);
}

#[test]
fn load_does_not_wait_for_lazy_images() {
    let mut page = Page::new("<img src=slow loading=lazy>", true);
    assert_eq!(page.asked(), ["slow"]);
    assert!(page.finished);
    assert_eq!(page.view.pending_subresources(), 1);
    page.images.open.store(true, Ordering::SeqCst);
    page.pump();
    assert_eq!(page.view.image_stats().decoded, 1);

    // The same image wanted by another one holds it back.
    let mut page = Page::new("<img src=slow loading=lazy><img src=slow>", true);
    assert!(!page.finished);
    page.images.open.store(true, Ordering::SeqCst);
    page.pump();
    assert!(page.finished);
    assert_eq!(page.asked(), ["slow"]);
}

#[test]
fn scripts_see_an_image_that_has_not_begun() {
    let page = Page::new(
        &format!(
            "{TALL}<img id=low src=low loading=lazy width=30 onload=\"console.log('loaded', \
             low.complete, low.naturalWidth)\"><script>onload = () => {{\
             console.log(low.complete, low.naturalWidth, low.width, low.currentSrc);\
             low.loading = 'eager' }}</script>"
        ),
        true,
    );
    assert_eq!(
        page.console,
        ["false 0 30 https://example.test/low", "loaded true 4"]
    );
}

#[test]
fn images_without_a_box_or_outside_the_document_wait() {
    let page = Page::new(
        "<img src=hidden loading=lazy style='display:none'><script>\
         const a = new Image; a.loading = 'lazy'; a.src = 'detached';\
         const b = new Image; b.loading = 'lazy'; b.src = 'inserted';\
         onload = () => document.body.append(b)</script>",
        true,
    );
    assert_eq!(page.asked(), ["inserted"]);
}

#[test]
fn a_changed_source_waits_again() {
    let mut page = Page::new(
        &format!(
            "{TALL}<img id=low src=one loading=lazy><script>onload = () => {{\
             low.src = 'two' }}</script>"
        ),
        true,
    );
    assert_eq!(page.asked(), Vec::<String>::new());
    page.scroll_to(5000.0);
    assert_eq!(page.asked(), ["two"]);
}

#[test]
fn scrolled_boxes_and_frames_count() {
    let mut page = Page::new(
        &format!(
            "<div id=box style='height:100px;overflow:auto'>{TALL}<img src=inner loading=lazy>\
             </div><iframe id=frame srcdoc=\"{TALL}<img src=framed loading=lazy>\"></iframe>"
        ),
        true,
    );
    assert_eq!(page.asked(), Vec::<String>::new());
    page.view.evaluate_script("box.scrollTop = 5000");
    page.pump();
    assert_eq!(page.asked(), ["inner"]);
    page.view.send_input(InputEvent::WheelAt {
        x: 20.0,
        y: 120.0,
        delta_x: 0.0,
        delta_y: 5000.0,
    });
    page.pump();
    assert_eq!(page.asked(), ["framed", "inner"]);
}

#[test]
fn sizes_are_right_after_the_view_is_resized() {
    let mut page = Page::new(
        "<p id=text style='margin:0;font:10px/10px monospace'>\
         one two three four five six seven <b id=last>eight</b></p><div id=below>x</div>\
         <script>const say = () => console.log(last.getBoundingClientRect().top, \
         below.getBoundingClientRect().top);\
         addEventListener('resize', say)</script>",
        true,
    );
    // The page's own layout is asked, not that of the page while it was parsed.
    page.view.evaluate_script("say()");
    page.pump();
    page.console.clear();
    page.view.resize(ViewConfig {
        width: 40,
        height: 300,
        scale_factor: 1.0,
    });
    page.pump();
    // The text is one px taller than its line.
    assert_eq!(page.console, ["69 80"]);
}

#[test]
fn an_image_keeps_its_place_before_it_loads() {
    let mut page = Page::new(
        "<style>.f{width:200px;height:auto}</style><p style='height:3000px'></p>
         <img class=f src=a.png loading=lazy width=500 height=300>
         <img class=f src=slow.png width=500 height=250><img class=f src=near.png width=500 height=300>",
        true,
    );
    page.run(
        "console.log([...document.images].map(i => i.offsetHeight + ' ' + \
         getComputedStyle(i).aspectRatio).join())",
    );
    // A loaded image has its own ratio.
    assert_eq!(
        page.console,
        ["120 auto 500 / 300,100 auto 500 / 250,200 auto 500 / 300"]
    );
}

#[test]
fn auto_sizes_choose_for_the_width_of_the_box() {
    let set = "srcset='s.png 100w, m.png 200w, l.png 400w'";
    let html = format!(
        "<style>img{{display:block;width:150px;height:auto}}</style>
         <img {set} loading=lazy sizes='auto, 400px' width=400 height=200>
         <img {set} loading=lazy sizes='400px'>
         <img {set} sizes='auto, 100px' width=400 height=200>
         <picture><source {} sizes=auto><img src=x.png sizes=auto loading=lazy></picture>",
        set.replace(".png", "2.png")
    );
    let mut page = Page::new(&html, true);
    page.run(
        "console.log([...document.images].map(i => i.currentSrc.split('/').pop() + ' ' + \
         i.offsetWidth + 'x' + i.offsetHeight).join())",
    );
    assert_eq!(
        page.console,
        ["m.png 150x75,l.png 150x150,s.png 150x75,m2.png 150x150"]
    );
    assert_eq!(page.asked().len(), 4, "{:?}", page.asked());
}
