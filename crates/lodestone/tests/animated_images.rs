//! Animated GIF images: the frame shown at given clock times on `View::pump(now)`, the loop
//! count, images that are not painted scheduling nothing, and a frame change doing no layout.
//! The frames are 4 x 4 px of the exact palette colours red, blue and green.

use std::time::{Duration, Instant};

use lodestone::{AllowAll, Engine, EngineConfig, Frame, Url, View, ViewConfig, ViewEvent};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn view() -> View {
    let engine = Engine::new(EngineConfig::default());
    engine.create_view(
        ViewConfig {
            width: 20,
            height: 20,
            scale_factor: 1.0,
        },
        Box::new(AllowAll),
    )
}

fn px(f: &Frame, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
}

/// 0 red, 1 blue, 2 green.
const PALETTE: &[u8] = &[255, 0, 0, 0, 0, 255, 0, 128, 0];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];

/// A 4x4 GIF of full frames: `(palette index, delay in centiseconds)`.
fn gif(frames: &[(u8, u16)], repeat: gif::Repeat) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, 4, 4, PALETTE).unwrap();
        enc.set_repeat(repeat).unwrap();
        for &(color, delay) in frames {
            let mut f = gif::Frame::from_indexed_pixels(4, 4, vec![color; 16], None);
            f.delay = delay;
            enc.write_frame(&f).unwrap();
        }
    }
    out
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for chunk in data.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/gif;base64,{}", base64(bytes))
}

const RESET: &str = "<!DOCTYPE html><style>body{margin:0}</style>";

fn load(v: &mut View, body: &str) {
    v.load_html(
        &format!("{RESET}{body}"),
        Url::parse("https://a.test/").unwrap(),
    );
    // Paint the loaded page: the pumps under test only watch the animation.
    let _ = v.render();
    v.drain_events();
}

fn invalidated(events: &[ViewEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, ViewEvent::FrameInvalidated))
}

#[test]
fn a_gif_shows_the_frame_for_the_time_since_load() {
    // 100 ms red, 50 ms blue, 100 ms green; loops forever (one cycle: 250 ms).
    let bytes = gif(&[(0, 10), (1, 5), (2, 10)], gif::Repeat::Infinite);
    let mut v = view();
    load(
        &mut v,
        &format!(
            "<img src='{}' width=4 height=4 style='display:block'>",
            data_url(&bytes)
        ),
    );
    let t0 = Instant::now();
    let status = v.pump(t0);
    assert_eq!(px(&v.render(), 1, 1), RED);
    let wake = status.next_wakeup.expect("an animated image wants a pump");
    assert!(wake >= t0 + ms(100) && wake <= t0 + ms(101), "{wake:?}");
    let before = v.debug_counters();
    // 99 ms: still frame 0, the next change is 1 ms away.
    let status = v.pump(t0 + ms(99));
    assert_eq!(px(&v.render(), 1, 1), RED);
    let wake = status.next_wakeup.expect("a frame change is due");
    assert!(wake >= t0 + ms(100) && wake <= t0 + ms(101), "{wake:?}");
    assert!(!invalidated(&v.drain_events()), "nothing changed yet");
    // 100 ms: frame 1 (blue); the next change is 50 ms away.
    let status = v.pump(t0 + ms(100));
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    assert!(status.wants_frame, "the frame changed");
    assert!(invalidated(&v.drain_events()));
    let wake = status.next_wakeup.expect("a frame change is due");
    assert!(wake >= t0 + ms(150) && wake <= t0 + ms(151), "{wake:?}");
    // 150 ms: frame 2 (green).
    v.pump(t0 + ms(150));
    assert_eq!(px(&v.render(), 1, 1), GREEN);
    // 250 ms: one cycle later, frame 0 again.
    v.pump(t0 + ms(250));
    assert_eq!(px(&v.render(), 1, 1), RED);
    // A frame change does no restyle, no layout and no display list build: only the image's
    // pixels changed.
    let after = v.debug_counters();
    assert_eq!(after.relayouts, before.relayouts);
    assert_eq!(after.restyles, before.restyles);
    assert_eq!(after.paint_only_updates, before.paint_only_updates);
    assert_eq!(after.display_list_builds, before.display_list_builds);
}

#[test]
fn a_gif_with_loop_count_one_plays_twice_then_rests_on_the_last_frame() {
    // 100 ms red, 100 ms blue. A wire loop count of 1 repeats once, as browsers show it: two
    // plays (400 ms) in total.
    let bytes = gif(&[(0, 10), (1, 10)], gif::Repeat::Finite(1));
    let mut v = view();
    load(
        &mut v,
        &format!(
            "<img src='{}' width=4 height=4 style='display:block'>",
            data_url(&bytes)
        ),
    );
    let t0 = Instant::now();
    v.pump(t0);
    assert_eq!(px(&v.render(), 1, 1), RED);
    let status = v.pump(t0 + ms(100));
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    assert!(status.wants_frame);
    // Second play: red again at 200 ms, blue at 300 ms.
    let status = v.pump(t0 + ms(200));
    assert!(status.wants_frame, "the second play starts");
    assert_eq!(px(&v.render(), 1, 1), RED);
    let wake = status.next_wakeup.expect("a frame change is due");
    assert!(wake >= t0 + ms(300) && wake <= t0 + ms(301), "{wake:?}");
    v.pump(t0 + ms(300));
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    v.drain_events();
    // Played twice: at 400 ms it stays on the last frame and asks for no more pumps.
    let status = v.pump(t0 + ms(400));
    assert_eq!(status.next_wakeup, None);
    assert!(!status.wants_frame);
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    assert!(!invalidated(&v.drain_events()));
    let status = v.pump(t0 + ms(5000));
    assert_eq!(status.next_wakeup, None);
    assert!(!status.wants_frame);
    assert_eq!(px(&v.render(), 1, 1), BLUE);
}

#[test]
fn a_gif_without_a_loop_block_plays_once() {
    // GifEncoder writes no NETSCAPE2.0 block for `Repeat::Finite(0)`: the animation plays its
    // 200 ms once and stops on the last frame.
    let bytes = gif(&[(0, 10), (1, 10)], gif::Repeat::Finite(0));
    let mut v = view();
    load(
        &mut v,
        &format!(
            "<img src='{}' width=4 height=4 style='display:block'>",
            data_url(&bytes)
        ),
    );
    let t0 = Instant::now();
    v.pump(t0);
    assert_eq!(px(&v.render(), 1, 1), RED);
    let status = v.pump(t0 + ms(100));
    assert!(status.wants_frame);
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    v.drain_events();
    let status = v.pump(t0 + ms(200));
    assert_eq!(status.next_wakeup, None);
    assert!(!status.wants_frame, "no second play");
    assert_eq!(px(&v.render(), 1, 1), BLUE);
    assert!(!invalidated(&v.drain_events()));
    let status = v.pump(t0 + ms(5000));
    assert_eq!(status.next_wakeup, None);
    assert!(!status.wants_frame);
    assert_eq!(px(&v.render(), 1, 1), BLUE);
}

#[test]
fn a_gif_that_is_not_painted_schedules_no_frames() {
    let bytes = gif(&[(0, 10), (1, 10)], gif::Repeat::Infinite);
    for tag in [
        format!(
            "<img src='{}' width=4 height=4 style='display:none'>",
            data_url(&bytes)
        ),
        format!("<img src='{}' width=4 height=4 hidden>", data_url(&bytes)),
        format!(
            "<img src='{}' width=4 height=4 style='visibility:hidden'>",
            data_url(&bytes)
        ),
    ] {
        let mut v = view();
        load(&mut v, &tag);
        let t0 = Instant::now();
        let status = v.pump(t0);
        assert_eq!(status.next_wakeup, None, "{tag}");
        assert!(!status.wants_frame, "{tag}");
        let status = v.pump(t0 + ms(100));
        assert_eq!(status.next_wakeup, None, "{tag}");
        assert!(!status.wants_frame, "{tag}");
        assert!(!invalidated(&v.drain_events()), "{tag}");
    }
    // Shown later (`display: block`), the animation starts at that pump, from frame 0.
    let mut v = view();
    load(
        &mut v,
        &format!(
            "<img id=i src='{}' width=4 height=4 style='display:none'>",
            data_url(&bytes)
        ),
    );
    let t0 = Instant::now();
    v.pump(t0);
    v.mutate(|d| {
        let el = d.element_by_id("i").unwrap();
        assert!(d.set_attribute(el, "style", "display:block"));
    });
    let t1 = t0 + ms(500);
    let status = v.pump(t1);
    let wake = status.next_wakeup.expect("now painted, the image animates");
    assert!(wake >= t1 + ms(100) && wake <= t1 + ms(101), "{wake:?}");
    assert_eq!(px(&v.render(), 1, 1), RED);
    v.pump(t1 + ms(100));
    assert_eq!(px(&v.render(), 1, 1), BLUE);
}

#[test]
fn an_animated_background_image_advances_too() {
    let bytes = gif(&[(0, 10), (1, 10)], gif::Repeat::Infinite);
    let mut v = view();
    load(
        &mut v,
        &format!(
            "<div style='width:4px;height:4px;background-image:url(\"{}\")'></div>",
            data_url(&bytes)
        ),
    );
    let t0 = Instant::now();
    v.pump(t0);
    assert_eq!(px(&v.render(), 1, 1), RED);
    let status = v.pump(t0 + ms(100));
    assert!(status.wants_frame);
    assert_eq!(px(&v.render(), 1, 1), BLUE);
}
