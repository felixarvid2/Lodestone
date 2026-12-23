//! Host chrome. Render a separate, fixed document above the page bitmap.
//! The only input from a page is a bounded plain-text label. The host of the page, next to it, is
//! the broker's own.
use super::tabs::LIMIT;
use lodestone::{AllowAll, Engine, Frame, Url, View, ViewConfig};
use std::fmt::Write;
use winit::keyboard::{Key, NamedKey};

pub(super) const HEIGHT: u32 = 42;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Open,
    Select(usize),
    Close(usize),
    Address,
    Retry,
}

pub(super) fn shortcut(key: &Key, mods: u8, active: usize, count: usize) -> Option<Action> {
    use Action::*;
    match key {
        Key::Named(NamedKey::Tab) if mods == 1 => Some(Select((active + 1) % count)),
        Key::Named(NamedKey::Tab) if mods == 3 => Some(Select((active + count - 1) % count)),
        Key::Character(c) if mods == 1 => match c.as_str() {
            "t" | "T" => Some(Open),
            "w" | "W" => Some(Close(active)),
            _ if matches!(c.as_bytes(), [b'1'..=b'8']) => {
                Some(Select((c.as_bytes()[0] - b'1') as usize))
            }
            "9" => Some(Select(count - 1)),
            _ => None,
        },
        _ => None,
    }
}

/// Where the page is from, by the broker's address of it: the host in ASCII, with the scheme when
/// it is not `https`. Of a long one the end says who owns it.
fn site(address: &str) -> Option<String> {
    /// So that what is shown never has to be cut at that end.
    const FITS: usize = 25;
    let url = Url::parse(address).ok()?;
    let mut site = url.host_str()?.to_owned();
    if let Some(port) = url.port() {
        write!(site, ":{port}").ok()?;
    }
    let scheme = match url.scheme() {
        "https" => String::new(),
        other => format!("{other}://"),
    };
    // A serialized host is ASCII.
    let cut = (site.len() + scheme.len()).saturating_sub(FITS);
    if cut > 0 {
        site = format!("…{}", site.get(cut..)?);
    }
    Some(scheme + &site)
}

pub(super) struct Strip {
    ui: Box<View>,
    scale: f32,
    pub(super) image: Frame,
}

impl Strip {
    pub(super) fn new(
        width: u32,
        scale: f32,
        titles: &[&str],
        (active, address): (usize, &str),
        failed: bool,
    ) -> Self {
        let config = ViewConfig {
            width,
            height: (scale * (if failed { HEIGHT + 96 } else { HEIGHT }) as f32).round() as u32,
            scale_factor: scale,
        };
        let mut ui =
            Box::new(Engine::new(Default::default()).create_view(config, Box::new(AllowAll)));
        let mut html = include_str!("strip.html").to_string();
        let available = (width as f32 / scale) as usize;
        // What the location button takes: with room for a host, for its name, or none.
        let location = match available {
            640.. => 240,
            440.. => 127,
            _ => 0,
        };
        let count = titles.len();
        let space = available.saturating_sub(if location > 0 { location + 59 } else { 52 });
        let step = (space / count).min(210);
        for i in 0..count {
            let left = 6 + i * step;
            let class = if i == active { "selected" } else { "tab" };
            let close = step >= 76;
            let pad = if close { 32 } else { 4 };
            write!(html, r#"<div class="{class}" id="tab{i}" style="left:{left}px;width:{}px;padding-right:{pad}px">{}</div>"#,step.saturating_sub(4),i+1).unwrap();
            if close {
                write!(
                    html,
                    r#"<div class="close" id="close{i}" style="left:{}px">×</div>"#,
                    left + step - 34
                )
                .unwrap();
            }
        }
        if count < LIMIT {
            write!(
                html,
                r#"<div class="plus" id="new" style="left:{}px">+</div>"#,
                6 + count * step
            )
            .unwrap();
        }
        let site = site(address).filter(|_| location > 127);
        if location > 0 {
            let class = if site.is_some() { "site" } else { "" };
            let text = site.as_deref().unwrap_or("Address · Ctrl+L");
            write!(
                html,
                r#"<div id="address" class="{class}" style="width:{location}px"><span id="address">{text}</span></div>"#
            )
            .unwrap();
        }
        if failed {
            html.push_str(r#"<p>This tab stopped.</p><div id="retry">Reload · F5</div>"#);
        }
        ui.load_html(&html, Url::parse("about:blank").unwrap());
        ui.mutate(|doc| {
            for (i, title) in titles.iter().enumerate() {
                let label: String = title
                    .chars()
                    .filter(|c| {
                        !c.is_control()
                            && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                    })
                    .take(48)
                    .collect();
                let node = doc.element_by_id(&format!("tab{i}")).unwrap();
                let text = doc.create_text(&format!("   {label}"));
                doc.append_child(node, text);
            }
        });
        let image = ui.render();
        Self { ui, scale, image }
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<Action> {
        let id = self.ui.hit_test(x / self.scale, y / self.scale)?.id?;
        match id.as_str() {
            "retry" => Some(Action::Retry),
            "new" => Some(Action::Open),
            "address" => Some(Action::Address),
            _ if id.starts_with("close") => Some(Action::Close(id[5..].parse().ok()?)),
            _ => Some(Action::Select(id.strip_prefix("tab")?.parse().ok()?)),
        }
    }

    /// The page never owns pixels in the host row. During resize or a
    /// switch show an empty viewport until a matching frame arrives.
    pub(super) fn compose(&self, out: &mut Frame, height: u32, page: Option<&Frame>) {
        out.width = self.image.width;
        out.height = height + (HEIGHT as f32 * self.scale).round() as u32;
        let len = out.height as usize * out.width as usize * 4;
        out.rgba.clear();
        out.rgba
            .extend_from_slice(&self.image.rgba[..len.min(self.image.rgba.len())]);
        if let Some(frame) = page
            && frame.width == out.width
            && frame.height == height
            && out.rgba.len() + frame.rgba.len() == len
        {
            out.rgba.extend_from_slice(&frame.rgba);
        }
        out.rgba.resize(len, 255);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strip_controls_use_host_coordinates_and_plain_text() {
        for scale in [1., 1.5, 2.] {
            let s = Strip::new(
                (800. * scale) as u32,
                scale,
                &["</div><div id=new>", "Second"],
                (1, "https://a.test/"),
                false,
            );
            for (x, a) in [
                (31., Action::Select(0)),
                (192., Action::Close(0)),
                (257., Action::Select(1)),
                (441., Action::Open),
                (720., Action::Address),
            ] {
                assert_eq!(s.hit(x * scale, 21. * scale), Some(a), "{x} at {scale}");
            }
            assert_eq!(s.hit(40., 44. * scale), None);
        }
    }
    #[test]
    fn the_strip_names_the_host_that_the_broker_knows() {
        for (address, want) in [
            (
                "https://bank.example/sign-in?a=https://other.example",
                "bank.example",
            ),
            ("http://127.0.0.1:8000/x", "http://127.0.0.1:8000"),
            (
                "https://xn--bnk-ula.example:444/",
                "xn--bnk-ula.example:444",
            ),
            (
                "https://bank.example.accounts.sign-in.attacker.example/",
                "….sign-in.attacker.example",
            ),
            (
                "http://bank.example.accounts.attacker.example/",
                "http://…s.attacker.example",
            ),
        ] {
            assert_eq!(site(address).as_deref(), Some(want));
        }
        for address in ["", "about:blank", "file:///etc/passwd"] {
            assert_eq!(site(address), None);
        }
        let strip = |width, address| Strip::new(width, 1., &["Bank"], (0, address), false);
        let ends = |s: &Strip| {
            // The columns of the button that are not all background.
            let (w, back) = (s.image.width as usize, [0xf6, 0xf9, 0xff]);
            let ink = |x: usize| (12..30).any(|y| s.image.rgba[(y * w + x) * 4..][..3] != back);
            let columns: Vec<usize> = (w - 240..w - 14).filter(|&x| ink(x)).collect();
            (columns[0], *columns.last().unwrap())
        };
        let (left, right) = ends(&strip(800, "https://a.example/"));
        assert!(left > 700 && right > 770, "{left} {right}");
        // The widest text ends where the short one does.
        let wide = strip(800, "https://mmmmmmmmmmmmmmmmmmmmmmmmmmmmm.a.example/");
        assert_eq!(ends(&wide).1, right);
        // A narrow window has only the button.
        assert_eq!(
            strip(600, "https://a.example/").image.rgba,
            strip(600, "").image.rgba
        );
    }
    #[test]
    fn retry_button_only_exists_on_the_host_error_page() {
        for scale in [1., 1.5, 3.] {
            for failed in [false, true] {
                let s = Strip::new(
                    (640. * scale) as u32,
                    scale,
                    &["Tab stopped"],
                    (0, ""),
                    failed,
                );
                assert_eq!(
                    s.hit(55. * scale, 105. * scale),
                    failed.then_some(Action::Retry)
                );
                assert_eq!(s.hit(55. * scale, 20. * scale), Some(Action::Select(0)));
            }
        }
    }
    #[test]
    fn a_page_can_only_draw_below_the_strip() {
        let s = Strip::new(640, 1., &["A", "B", "C", "D"], (0, ""), false);
        let mut out = Frame {
            width: 0,
            height: 0,
            rgba: vec![],
        };
        let page = Frame {
            width: 640,
            height: 4,
            rgba: vec![7; 640 * 4 * 4],
        };
        s.compose(&mut out, 4, Some(&page));
        let top = s.image.rgba.len();
        assert_eq!(&out.rgba[..top], &s.image.rgba);
        assert_eq!(&out.rgba[top..], &page.rgba);
        s.compose(&mut out, 4, None);
        assert!(out.rgba[top..].iter().all(|n| *n == 255));
    }
    #[test]
    fn shortcuts_wrap_and_ignore_plain_tab() {
        let tab = Key::Named(NamedKey::Tab);
        assert_eq!(shortcut(&tab, 0, 1, 3), None);
        assert_eq!(shortcut(&tab, 1, 2, 3), Some(Action::Select(0)));
        assert_eq!(shortcut(&tab, 3, 0, 3), Some(Action::Select(2)));
        assert_eq!(
            shortcut(&Key::Character("9".into()), 1, 0, 3),
            Some(Action::Select(2))
        );
    }
}
