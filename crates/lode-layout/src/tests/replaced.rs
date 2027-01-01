//! Replaced `<img>` sizing and placement (CSS 2.2 §10.3.2, §10.3.4, §10.6.2, §10.4).
//!
//! The fake text system makes every character 8px wide and every line 19.2px tall at 16px.

use std::sync::Arc;

use lode_image::DecodedImage;

use super::*;
use crate::{ControlMark, ImageMap};
use lode_css::ObjectViewBox;

fn image(w: u32, h: u32) -> Arc<DecodedImage> {
    Arc::new(
        DecodedImage::from_premultiplied(w, h, vec![255; (w * h * 4) as usize]).expect("image"),
    )
}

/// Lays out `<p>` containing an `<img>` with `style` (inline unless the style says otherwise),
/// whose image is `natural` (`None`: broken). Returns the box of the `img`.
fn img_box(natural: Option<(u32, u32)>, f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.replaced = true;
    f(&mut s);
    let img = d.el(p, "img", s);
    let mut images = ImageMap::new();
    if let Some((w, h)) = natural {
        images.insert(img, image(w, h).into());
    }
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    get_any(&t, img).clone()
}

fn size_of(b: &LayoutBox) -> (f32, f32) {
    (b.dimensions.content.width, b.dimensions.content.height)
}

/// Lays out an inline `<img>` showing `image` with `style`; returns the box of the `img`.
fn image_box(image: Arc<DecodedImage>, f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.replaced = true;
    f(&mut s);
    let img = d.el(p, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, crate::ImageEntry::loaded(image, 1.0));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    get_any(&t, img).clone()
}

/// A 4 x 2 image as stored in the file, with the EXIF orientation 6 (a 90° clockwise turn),
/// so it is upright at 2 x 4. The stored left half is red and the right half blue.
fn rotated_image() -> Arc<DecodedImage> {
    let mut px = Vec::new();
    for _ in 0..2 {
        for x in 0..4 {
            px.extend_from_slice(if x < 2 {
                &[255, 0, 0, 255]
            } else {
                &[0, 0, 255, 255]
            });
        }
    }
    Arc::new(DecodedImage::from_stored(4, 2, px, lode_image::Orientation::Rotate90).unwrap())
}

#[test]
fn stretch_width_sizes_a_replaced_box() {
    let image = image(10, 10);
    // `stretch(25%)` of the 400px paragraph, with the margins off the argument.
    let b = image_box(Arc::clone(&image), |s| {
        s.size_keywords.width = lode_css::SizeKeyword::StretchLp(LP::Percent(25.0));
        s.margin.left = LPA::Px(10.0);
        s.margin.right = LPA::Px(10.0);
    });
    assert_eq!(size_of(&b), (80.0, 80.0));
    // `stretch` fills the paragraph less the horizontal margins and edges.
    let b = image_box(Arc::clone(&image), |s| {
        s.size_keywords.width = lode_css::SizeKeyword::Stretch;
        s.padding.left = LP::Px(10.0);
        s.padding.right = LP::Px(10.0);
        s.margin.left = LPA::Px(20.0);
        s.margin.right = LPA::Px(20.0);
    });
    assert_eq!(size_of(&b), (340.0, 340.0));
    // `max-width: stretch(50%)` caps a wider width at half the paragraph.
    let b = image_box(Arc::clone(&image), |s| {
        s.size_keywords.max_width = lode_css::SizeKeyword::StretchLp(LP::Percent(50.0));
        s.width = LPA::Px(300.0);
    });
    assert_eq!(size_of(&b), (200.0, 200.0));
}

#[test]
fn image_orientation_none_uses_the_pixels_and_size_as_stored() {
    let image = rotated_image();
    // `from-image` is the initial value: the upright image, 2 x 4.
    let b = image_box(Arc::clone(&image), |_| {});
    assert_eq!(size_of(&b), (2.0, 4.0));
    let shown = b.replaced.as_ref().and_then(|r| r.image.clone()).unwrap();
    assert!(Arc::ptr_eq(&shown, &image));
    // A lone width takes the upright ratio.
    let b = image_box(Arc::clone(&image), |s| s.width = LPA::Px(8.0));
    assert_eq!(size_of(&b), (8.0, 16.0));
    // `none`: the file's pixels and size, 4 x 2, and the stored ratio.
    let b = image_box(Arc::clone(&image), |s| {
        s.image_orientation = lode_css::ImageOrientation::None;
    });
    assert_eq!(size_of(&b), (4.0, 2.0));
    let shown = b.replaced.as_ref().and_then(|r| r.image.clone()).unwrap();
    assert!(!Arc::ptr_eq(&shown, &image));
    assert_eq!((shown.width(), shown.height()), (4, 2));
    assert_eq!(&shown.rgba()[..4], &[255, 0, 0, 255]);
    let b = image_box(Arc::clone(&image), |s| {
        s.image_orientation = lode_css::ImageOrientation::None;
        s.width = LPA::Px(8.0);
    });
    assert_eq!(size_of(&b), (8.0, 4.0));
    // The stored image is made once and shared by every box that uses it.
    let b = image_box(image, |s| {
        s.image_orientation = lode_css::ImageOrientation::None;
    });
    let again = b.replaced.as_ref().and_then(|r| r.image.clone()).unwrap();
    assert!(Arc::ptr_eq(&again, &shown));
}

#[test]
fn image_orientation_none_keeps_an_image_without_an_exif_orientation() {
    // With no EXIF orientation the stored pixels are the decoded ones: `none` shows them and
    // does not make the image broken.
    let image = image(3, 2);
    let b = image_box(Arc::clone(&image), |s| {
        s.image_orientation = lode_css::ImageOrientation::None;
    });
    assert_eq!(size_of(&b), (3.0, 2.0));
    let shown = b.replaced.as_ref().and_then(|r| r.image.clone()).unwrap();
    assert!(Arc::ptr_eq(&shown, &image));
}

#[test]
fn natural_size_is_the_default() {
    let b = img_box(Some((30, 20)), |_| {});
    assert_eq!(size_of(&b), (30.0, 20.0));
    assert!(b.replaced.as_ref().is_some_and(|r| r.image.is_some()));
}

#[test]
fn width_alone_keeps_the_ratio_and_height_alone_too() {
    let b = img_box(Some((30, 20)), |s| s.width = LPA::Px(60.0));
    assert_eq!(size_of(&b), (60.0, 40.0));
    let b = img_box(Some((30, 20)), |s| s.height = LPA::Px(10.0));
    assert_eq!(size_of(&b), (15.0, 10.0));
}

#[test]
fn both_sizes_stretch_the_image() {
    let b = img_box(Some((30, 20)), |s| {
        s.width = LPA::Px(7.0);
        s.height = LPA::Px(90.0);
    });
    assert_eq!(size_of(&b), (7.0, 90.0));
}

#[test]
fn percentage_width_resolves_against_the_containing_block() {
    // The paragraph is 400 wide.
    let b = img_box(Some((30, 20)), |s| s.width = LPA::Percent(50.0));
    assert_eq!(size_of(&b), (200.0, 400.0 / 3.0));
}

#[test]
fn max_width_scales_down_with_the_ratio() {
    let b = img_box(Some((300, 150)), |s| s.max_width = LPA::Px(100.0));
    assert_eq!(size_of(&b), (100.0, 50.0));
    // The responsive idiom: `max-width: 100%` of a 400 wide block, image 1000 wide.
    let b = img_box(Some((1000, 500)), |s| s.max_width = LPA::Percent(100.0));
    assert_eq!(size_of(&b), (400.0, 200.0));
}

#[test]
fn min_width_scales_up_with_the_ratio() {
    let b = img_box(Some((10, 20)), |s| s.min_width = LPA::Px(40.0));
    assert_eq!(size_of(&b), (40.0, 80.0));
}

#[test]
fn min_and_max_clamp_a_given_size() {
    let b = img_box(Some((30, 20)), |s| {
        s.width = LPA::Px(500.0);
        s.max_width = LPA::Px(120.0);
    });
    assert_eq!(size_of(&b), (120.0, 80.0));
}

#[test]
fn aspect_ratio_property_replaces_the_natural_ratio() {
    let b = img_box(Some((30, 20)), |s| {
        s.aspect_ratio = Some(1.0);
        s.width = LPA::Px(50.0);
    });
    assert_eq!(size_of(&b), (50.0, 50.0));
    // Without a size: the natural width and the height from the ratio.
    let b = img_box(Some((30, 20)), |s| s.aspect_ratio = Some(2.0));
    assert_eq!(size_of(&b), (30.0, 15.0));
}

/// The expected sizes are Chromium's.
#[test]
fn size_containment_hides_the_natural_size() {
    let contained = |f: &dyn Fn(&mut ComputedStyle)| {
        size_of(&img_box(Some((40, 10)), |s| {
            s.contain = lode_css::Contain::SIZE;
            f(s);
        }))
    };
    let intrinsic = |s: &mut ComputedStyle| {
        s.contain_intrinsic_width.length = Some(30.0);
        s.contain_intrinsic_height.length = Some(20.0);
    };
    assert_eq!(contained(&|_| ()), (0.0, 0.0));
    assert_eq!(contained(&intrinsic), (30.0, 20.0));
    let wide = contained(&|s| {
        intrinsic(s);
        s.width = LPA::Px(60.0);
    });
    assert_eq!(wide, (60.0, 20.0));
    let hinted = contained(&|s| {
        s.width = LPA::Px(100.0);
        s.aspect_ratio = Some(2.5);
        s.aspect_ratio_auto = true;
    });
    assert_eq!(hinted, (100.0, 40.0));
}

#[test]
fn an_automatic_aspect_ratio_yields_to_the_natural_ratio() {
    let ratio = |s: &mut ComputedStyle| {
        s.aspect_ratio = Some(1.0);
        s.aspect_ratio_auto = true;
        s.width = LPA::Px(60.0);
    };
    assert_eq!(size_of(&img_box(Some((30, 20)), ratio)), (60.0, 40.0));
}

#[test]
fn box_sizing_border_box_counts_padding_and_border() {
    let b = img_box(Some((30, 20)), |s| {
        s.box_sizing = BoxSizing::BorderBox;
        s.width = LPA::Px(60.0);
        s.padding.left = LP::Px(5.0);
        s.padding.right = LP::Px(5.0);
        s.border_width.left = 2.0;
        s.border_width.right = 2.0;
    });
    // Content 46 wide, height from the ratio of the content box.
    assert_eq!(b.dimensions.content.width, 46.0);
    assert!(approx(b.dimensions.content.height, 46.0 * 20.0 / 30.0));
}

#[test]
fn broken_image_keeps_its_specified_size_or_is_empty() {
    let b = img_box(None, |s| {
        s.width = LPA::Px(30.0);
        s.height = LPA::Px(20.0);
    });
    assert_eq!(size_of(&b), (30.0, 20.0));
    assert!(b.replaced.as_ref().is_some_and(|r| r.image.is_none()));
    // Width only, no natural ratio: height 0.
    let b = img_box(None, |s| s.width = LPA::Px(30.0));
    assert_eq!(size_of(&b), (30.0, 0.0));
    // Nothing specified: 0 x 0.
    let b = img_box(None, |_| {});
    assert_eq!(size_of(&b), (0.0, 0.0));
}

#[test]
fn inline_image_sits_on_the_baseline_and_makes_the_line_tall() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    d.text(p, "ab");
    let img = d.el(p, "img", inline());
    d.text(p, "cd");
    let mut images = ImageMap::new();
    images.insert(img, image(20, 50).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let pb = get(&t, p);
    assert_eq!(pb.lines.len(), 1);
    let line = &pb.lines[0];
    assert_eq!(line.atomics.len(), 1);
    let im = &line.atomics[0].layout;
    // Its bottom margin edge is the baseline (§10.8): the line holds the 50 px above it.
    let m = im.dimensions.margin_box();
    assert!(
        approx(m.y + m.height, line.baseline),
        "{m:?} {}",
        line.baseline
    );
    assert!(pb.dimensions.content.height >= 50.0);
    // Placed between the two text runs: 16 px of "ab" before it.
    assert!(approx(m.x, pb.dimensions.content.x + 16.0));
}

#[test]
fn block_image_is_block_level_and_auto_margins_centre_it() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = block();
    s.margin.left = LPA::Auto;
    s.margin.right = LPA::Auto;
    let img = d.el(body, "img", s);
    let below = d.el(body, "div", sized(10.0));
    let mut images = ImageMap::new();
    images.insert(img, image(100, 40).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, img);
    assert_eq!(size_of(b), (100.0, 40.0));
    // 800 wide viewport: centred.
    assert!(approx(b.dimensions.content.x, 350.0));
    // No baseline gap: the next block starts right below.
    assert!(approx(get(&t, below).dimensions.border_box().y, 40.0));
    assert!(b.lines.is_empty() && b.children.is_empty());
}

#[test]
fn block_image_does_not_stretch_to_the_container() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let img = d.el(body, "img", block());
    let mut images = ImageMap::new();
    images.insert(img, image(100, 40).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    assert_eq!(size_of(get(&t, img)), (100.0, 40.0));
}

#[test]
fn image_contributes_its_width_to_shrink_to_fit() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, None);
    let holder = d.el(p, "span", ib());
    let img = d.el(holder, "img", inline());
    let mut images = ImageMap::new();
    images.insert(img, image(70, 10).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    assert_eq!(get_any(&t, holder).dimensions.content.width, 70.0);
}

#[test]
fn image_children_and_generated_content_are_ignored() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let img = d.el(p, "img", inline());
    d.text(img, "fallback");
    let mut images = ImageMap::new();
    images.insert(img, image(5, 5).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get_any(&t, img);
    assert!(b.lines.is_empty() && b.children.is_empty());
    assert_eq!(size_of(b), (5.0, 5.0));
}

#[test]
fn no_image_map_means_broken_images() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let img = d.el(p, "img", inline());
    let t = d.layout();
    let b = get_any(&t, img);
    assert_eq!(size_of(b), (0.0, 0.0));
    assert!(b.replaced.is_some());
}

#[test]
fn huge_natural_sizes_stay_finite() {
    let b = img_box(Some((16384, 2048)), |s| s.width = LPA::Px(1e30));
    assert!(b.dimensions.content.width.is_finite() && b.dimensions.content.height.is_finite());
}

/// An `<img>` of pixel size `w` x `h` and density `density`, styled by `f`.
fn dense_box(w: u32, h: u32, density: f32, f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.replaced = true;
    f(&mut s);
    let img = d.el(p, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, crate::ImageEntry::loaded(image(w, h), density));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    get_any(&t, img).clone()
}

#[test]
fn density_divides_the_natural_size() {
    let b = dense_box(60, 40, 2.0, |_| {});
    assert_eq!(size_of(&b), (30.0, 20.0));
    let b = dense_box(60, 40, 1.5, |_| {});
    assert!(approx(b.dimensions.content.width, 40.0));
    assert!(approx(b.dimensions.content.height, 80.0 / 3.0));
    // A density below 1 enlarges the image.
    let b = dense_box(30, 20, 0.5, |_| {});
    assert_eq!(size_of(&b), (60.0, 40.0));
}

#[test]
fn density_corrects_the_natural_size_when_only_one_side_is_set() {
    // The ratio is that of the pixels; the density only matters when a size comes from the image.
    let b = dense_box(60, 40, 2.0, |s| s.width = LPA::Px(90.0));
    assert_eq!(size_of(&b), (90.0, 60.0));
    let b = dense_box(60, 40, 2.0, |s| s.height = LPA::Px(10.0));
    assert_eq!(size_of(&b), (15.0, 10.0));
    // `aspect-ratio` keeps the natural width (density corrected) and takes the height from it.
    let b = dense_box(60, 40, 2.0, |s| s.aspect_ratio = Some(1.0));
    assert_eq!(size_of(&b), (30.0, 30.0));
}

#[test]
fn density_limits_apply_to_the_natural_size() {
    let b = dense_box(400, 200, 2.0, |s| s.max_width = LPA::Px(100.0));
    assert_eq!(size_of(&b), (100.0, 50.0));
}

#[test]
fn absurd_densities_are_clamped_or_ignored() {
    for d in [0.0, -3.0, f32::NAN, f32::INFINITY] {
        let b = dense_box(30, 20, d, |_| {});
        assert_eq!(size_of(&b), (30.0, 20.0));
    }
    let b = dense_box(100, 100, 1e9, |_| {});
    assert_eq!(size_of(&b), (1.0, 1.0));
    let b = dense_box(100, 100, 1e-9, |_| {});
    assert_eq!(size_of(&b), (10000.0, 10000.0));
}

#[test]
fn pending_image_is_a_replaced_box_without_alt() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.width = LPA::Px(30.0);
    s.height = LPA::Px(20.0);
    let img = d.el(p, "img", s);
    d.doc.set_attribute(img, "alt", "words");
    let mut images = ImageMap::new();
    images.insert(img, crate::ImageEntry::pending());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get_any(&t, img);
    assert_eq!(size_of(b), (30.0, 20.0));
    assert!(b.replaced.is_some() && b.lines.is_empty());
}

#[test]
fn broken_image_with_alt_lays_out_the_text() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let img = d.el(p, "img", inline());
    d.doc.set_attribute(img, "alt", "  abc  ");
    let t = d.layout();
    let b = get_any(&t, img);
    // The box holds the fallback icon and three characters of 8px.
    assert!(b.replaced.is_none());
    assert_eq!(b.dimensions.content.width, 16.0 + 24.0);
    assert!(b.dimensions.content.height > 0.0);
}

#[test]
fn broken_inline_image_in_standards_mode_uses_its_label_width() {
    for (width, height) in [
        (LPA::Px(404.), LPA::Auto),
        (LPA::Auto, LPA::Px(253.)),
        (LPA::Px(404.), LPA::Px(253.)),
    ] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(315.0));
        let img = d.el(
            p,
            "img",
            ComputedStyle {
                width,
                height,
                ..inline()
            },
        );
        d.doc.set_attribute(img, "alt", "abc");
        let t = d.layout();
        let (w, h) = size_of(get_any(&t, img));
        assert_eq!(w, 16.0 + 24.0);
        assert!((16.0..253.0).contains(&h));
    }
}

#[test]
fn narrow_inline_block_wraps_label_below_the_icon() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let img = d.el(
        p,
        "img",
        ComputedStyle {
            display: Display::InlineBlock,
            width: LPA::Px(24.0),
            ..inline()
        },
    );
    d.doc.set_attribute(img, "alt", "abc");
    let t = d.layout();
    let b = get_any(&t, img);
    assert_eq!(size_of(b), (24., 16. + 19.2));
    assert!(approx(get(&t, p).lines[0].rect.height, 16. + 19.2));
    assert!(b.replaced.is_none());
}

#[test]
fn broken_image_with_alt_keeps_specified_size_in_quirks_mode() {
    let mut d = Doc::new();
    d.doc.set_quirks_mode(true);
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.width = LPA::Px(100.0);
    s.height = LPA::Px(50.0);
    let img = d.el(p, "img", s);
    d.doc.set_attribute(img, "alt", "abc");
    let t = d.layout();
    assert_eq!(size_of(get_any(&t, img)), (100.0, 50.0));
}

#[test]
fn broken_image_with_empty_alt_shows_nothing() {
    for alt in ["", "   "] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let p = para(&mut d, body, Some(400.0));
        let img = d.el(p, "img", inline());
        d.doc.set_attribute(img, "alt", alt);
        let t = d.layout();
        let b = get_any(&t, img);
        assert!(b.replaced.is_some() && b.lines.is_empty());
        assert_eq!(size_of(b), (0.0, 0.0));
    }
}

#[test]
fn alt_text_is_capped() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(1e6));
    let img = d.el(p, "img", inline());
    d.doc.set_attribute(img, "alt", "a".repeat(5000));
    let t = d.layout();
    let w = get_any(&t, img).dimensions.content.width;
    assert_eq!(w, 16.0 + 8.0 * crate::MAX_ALT_CHARS as f32);
}

/// The box of an `<iframe>` (inline unless `f` changes the style) in a `<p>`, in a 400 px page.
fn frame_box(f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.replaced = true;
    f(&mut s);
    let el = d.el(p, "iframe", s);
    let t = d.layout();
    get_any(&t, el).clone()
}

#[test]
fn iframe_is_a_replaced_box_of_300_by_150_without_a_ratio() {
    let b = frame_box(|_| {});
    assert_eq!(size_of(&b), (300.0, 150.0));
    assert_eq!(
        b.replaced.as_ref().and_then(|r| r.control),
        Some(ControlMark::Frame)
    );
    assert!(b.children.is_empty() && b.lines.is_empty());
    // A lone width or height keeps the other natural side: there is no ratio.
    assert_eq!(
        size_of(&frame_box(|s| s.width = LPA::Px(60.0))),
        (60.0, 150.0)
    );
    assert_eq!(
        size_of(&frame_box(|s| s.height = LPA::Px(10.0))),
        (300.0, 10.0)
    );
    assert_eq!(
        size_of(&frame_box(|s| {
            s.width = LPA::Px(7.0);
            s.height = LPA::Px(90.0);
        })),
        (7.0, 90.0)
    );
}

#[test]
fn block_iframe_is_laid_out_as_a_replaced_block() {
    let b = frame_box(|s| s.display = Display::Block);
    assert_eq!(size_of(&b), (300.0, 150.0));
    // The `aspect-ratio` property still gives it a ratio.
    let b = frame_box(|s| {
        s.display = Display::Block;
        s.width = LPA::Px(100.0);
        s.aspect_ratio = Some(2.0);
    });
    assert_eq!(size_of(&b), (100.0, 50.0));
}

/// An absolutely positioned `img` of `natural` size inside a relative div 192px wide.
fn abs_img_box(natural: Option<(u32, u32)>, f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let container = d.el(
        body,
        "div",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(192.0),
            ..block()
        },
    );
    let mut s = inline();
    s.replaced = true;
    // `position: absolute` blockifies the display (CSS Display 3 §2.7).
    s.display = Display::Block;
    s.position = Position::Absolute;
    f(&mut s);
    let img = d.el(container, "img", s);
    let mut images = ImageMap::new();
    if let Some((w, h)) = natural {
        images.insert(img, image(w, h).into());
    }
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    get_any(&t, img).clone()
}

#[test]
fn out_of_flow_auto_width_is_the_natural_width_between_two_offsets() {
    // CSS 2.2 §10.3.8: the width is the inline replaced width (the natural width for
    // `auto`), even when `left` and `right` are both set; the box is then over-constrained
    // and `right` is ignored in a left-to-right containing block.
    let b = abs_img_box(Some((96, 60)), |s| {
        s.inset.left = LPA::Px(24.0);
        s.inset.right = LPA::Px(48.0);
        s.margin.left = LPA::Px(24.0);
        s.margin.right = LPA::Px(48.0);
    });
    assert_eq!(size_of(&b), (96.0, 60.0));
    assert_eq!(
        (b.dimensions.content.x, b.dimensions.content.y),
        (48.0, 0.0)
    );
}

#[test]
fn out_of_flow_given_width_still_overrides_the_natural_one() {
    let b = abs_img_box(Some((96, 60)), |s| {
        s.width = LPA::Px(30.0);
        s.height = LPA::Px(20.0);
        s.inset.left = LPA::Px(24.0);
        s.inset.right = LPA::Px(48.0);
    });
    assert_eq!(size_of(&b), (30.0, 20.0));
}

/// Lays out a replaced box of `natural` size inside a `flow-root` block `height` high and
/// 200 px wide. With `display: block` the image is a block-level box, otherwise an inline one.
fn image_in_height(
    height: f32,
    natural: Option<(u32, u32)>,
    block_level: bool,
    f: impl FnOnce(&mut ComputedStyle),
) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let wrap = d.el(
        body,
        "div",
        ComputedStyle {
            width: LPA::Px(200.0),
            height: LPA::Px(height),
            display: Display::FlowRoot,
            ..block()
        },
    );
    let mut s = if block_level { block() } else { inline() };
    s.replaced = true;
    f(&mut s);
    let img = d.el(wrap, "img", s);
    let mut images = ImageMap::new();
    if let Some((w, h)) = natural {
        images.insert(img, image(w, h).into());
    }
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    get_any(&t, img).clone()
}

#[test]
fn stretch_height_sizes_a_replaced_box_and_keeps_its_ratio() {
    // `height: stretch` of the 100px wrapper less the 10px bottom margin is 90px; the
    // 2:1 ratio makes the auto width 180px.
    let b = image_in_height(100.0, Some((50, 25)), false, |s| {
        s.size_keywords.height = lode_css::SizeKeyword::Stretch;
        s.margin.bottom = LPA::Px(10.0);
    });
    assert_eq!(size_of(&b), (180.0, 90.0));
    // The same as a block-level box.
    let b = image_in_height(100.0, Some((50, 25)), true, |s| {
        s.size_keywords.height = lode_css::SizeKeyword::Stretch;
        s.margin.bottom = LPA::Px(10.0);
    });
    assert_eq!(size_of(&b), (180.0, 90.0));
    // `stretch(L)` takes its argument less the vertical margins and box edges.
    let b = image_in_height(100.0, Some((50, 25)), true, |s| {
        s.size_keywords.height = lode_css::SizeKeyword::StretchLp(LP::Px(50.0));
        s.margin.top = LPA::Px(5.0);
        s.margin.bottom = LPA::Px(5.0);
        s.padding.top = LP::Px(2.0);
        s.padding.bottom = LP::Px(2.0);
    });
    // 50 - 10 margins - 4 padding = 36 content; 72 wide.
    assert_eq!(size_of(&b), (72.0, 36.0));
}

#[test]
fn min_and_max_stretch_height_clamp_a_replaced_box() {
    // `min-height: stretch` on a 50x50 image in a 200px high wrapper: 200x200 (the minimum
    // transfers through the ratio to the width).
    let b = image_in_height(200.0, Some((50, 50)), false, |s| {
        s.size_keywords.min_height = lode_css::SizeKeyword::Stretch;
    });
    assert_eq!(size_of(&b), (200.0, 200.0));
    // `max-height: stretch(60px)` caps the ratio-derived 100px height at 60px.
    let b = image_in_height(200.0, Some((50, 50)), false, |s| {
        s.width = LPA::Px(100.0);
        s.size_keywords.max_height = lode_css::SizeKeyword::StretchLp(LP::Px(60.0));
    });
    assert_eq!(size_of(&b), (100.0, 60.0));
    // Indefinite containing block height: `min-height: stretch` is 0, `max-height: stretch`
    // is none.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.replaced = true;
    s.size_keywords = lode_css::SizeKeywords {
        height: lode_css::SizeKeyword::Stretch,
        min_height: lode_css::SizeKeyword::Stretch,
        max_height: lode_css::SizeKeyword::Stretch,
        ..Default::default()
    }
    .into();
    let img = d.el(p, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, image(30, 20).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    // The paragraph's height is indefinite: the 30x20 natural size.
    assert_eq!(size_of(get_any(&t, img)), (30.0, 20.0));
}

#[test]
fn stretch_height_on_an_absolutely_positioned_replaced_box() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let container = d.el(
        body,
        "div",
        ComputedStyle {
            position: Position::Relative,
            width: LPA::Px(200.0),
            height: LPA::Px(400.0),
            ..block()
        },
    );
    let mut s = block();
    s.replaced = true;
    s.position = Position::Absolute;
    s.inset.top = LPA::Px(0.0);
    s.inset.left = LPA::Px(0.0);
    s.size_keywords = lode_css::SizeKeywords {
        width: lode_css::SizeKeyword::StretchLp(LP::Percent(75.0)),
        height: lode_css::SizeKeyword::StretchLp(LP::Percent(50.0)),
        ..Default::default()
    }
    .into();
    s.margin.right = LPA::Percent(25.0);
    s.margin.bottom = LPA::Percent(50.0);
    let img = d.el(container, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, image(10, 10).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    // 75% of 200 less 25% of 200 = 100 wide; 50% of 400 less 50% of 200 = 100 high.
    assert_eq!(size_of(get_any(&t, img)), (100.0, 100.0));
}

#[test]
fn stretch_height_on_a_replaced_box_is_robust() {
    for f in [
        lode_css::SizeKeyword::Stretch,
        lode_css::SizeKeyword::StretchLp(LP::Px(1e30)),
        lode_css::SizeKeyword::StretchLp(LP::Px(-1e30)),
        lode_css::SizeKeyword::StretchLp(LP::Percent(1e30)),
    ] {
        let b = image_in_height(100.0, Some((40, 20)), true, |s| {
            s.size_keywords.height = f.clone();
            s.size_keywords.min_height = f.clone();
            s.size_keywords.max_height = f;
            s.margin.top = LPA::Px(1e30);
            s.margin.bottom = LPA::Px(1e30);
        });
        let (w, h) = size_of(&b);
        assert!(w.is_finite() && h.is_finite() && w >= 0.0 && h >= 0.0);
    }
}

// ---- object-view-box (CSS Images 5 §5.1) ----

fn inset(top: f32, right: f32, bottom: f32, left: f32) -> Option<ObjectViewBox> {
    Some(ObjectViewBox::Inset {
        top: LP::Px(top),
        right: LP::Px(right),
        bottom: LP::Px(bottom),
        left: LP::Px(left),
    })
}

fn pct(v: f32) -> LP {
    LP::Percent(v)
}

#[test]
fn object_view_box_replaces_the_natural_size_and_ratio() {
    // inset(): the offsets come off the four edges.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = inset(5.0, 10.0, 5.0, 0.0).into();
    });
    assert_eq!(size_of(&b), (30.0, 10.0));
    // rect(): top and bottom are distances from the top edge, right and left from the left.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = Some(ObjectViewBox::Rect {
            top: LP::Px(2.0),
            right: LP::Px(30.0),
            bottom: LP::Px(12.0),
            left: LP::Px(5.0),
        })
        .into();
    });
    assert_eq!(size_of(&b), (25.0, 10.0));
    // xywh(): the corner and the size.
    let xywh = Some(ObjectViewBox::Xywh {
        x: LP::Px(5.0),
        y: LP::Px(2.0),
        width: LP::Px(10.0),
        height: LP::Px(4.0),
    });
    let b = img_box(Some((40, 20)), |s| s.object_view_box = xywh.clone().into());
    assert_eq!(size_of(&b), (10.0, 4.0));
    // A lone width takes the view box's ratio (10 : 4), and a lone height too.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = xywh.clone().into();
        s.width = LPA::Px(60.0);
    });
    assert_eq!(size_of(&b), (60.0, 24.0));
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = xywh.clone().into();
        s.height = LPA::Px(20.0);
    });
    assert_eq!(size_of(&b), (50.0, 20.0));
    // Both given sizes stretch the view box as before.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = xywh.into();
        s.width = LPA::Px(7.0);
        s.height = LPA::Px(90.0);
    });
    assert_eq!(size_of(&b), (7.0, 90.0));
}

#[test]
fn object_view_box_percentages_resolve_against_the_natural_size() {
    // 80 x 40 natural: inset(10% 20% 30% 40%) -> x 32..64, y 4..28.
    let b = img_box(Some((80, 40)), |s| {
        s.object_view_box = Some(ObjectViewBox::Inset {
            top: pct(10.0),
            right: pct(20.0),
            bottom: pct(30.0),
            left: pct(40.0),
        })
        .into();
    });
    assert_eq!(size_of(&b), (32.0, 24.0));
    // rect() with auto on all four sides is the whole natural box.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = Some(ObjectViewBox::Rect {
            top: pct(0.0),
            right: pct(100.0),
            bottom: pct(100.0),
            left: pct(0.0),
        })
        .into();
    });
    assert_eq!(size_of(&b), (40.0, 20.0));
    // rect(10% 75% 90% 25%) on 80 x 40: y 4..36, x 20..60.
    let b = img_box(Some((80, 40)), |s| {
        s.object_view_box = Some(ObjectViewBox::Rect {
            top: pct(10.0),
            right: pct(75.0),
            bottom: pct(90.0),
            left: pct(25.0),
        })
        .into();
    });
    assert_eq!(size_of(&b), (40.0, 32.0));
}

#[test]
fn object_view_box_with_density_uses_the_css_natural_size() {
    // 40 x 20 pixels at density 2 is 20 x 10 CSS px; the view box is cut from that.
    let img = image(40, 20);
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let p = para(&mut d, body, Some(400.0));
    let mut s = inline();
    s.object_view_box = inset(0.0, 5.0, 0.0, 5.0).into();
    let el = d.el(p, "img", s);
    let mut images = ImageMap::new();
    images.insert(el, crate::ImageEntry::loaded(img, 2.0));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get_any(&t, el);
    assert_eq!(size_of(b), (10.0, 10.0));
    // The same pixels at density 1 are 40 x 20 CSS px: the view box is 30 x 20.
    let img = image(40, 20);
    let b = image_box(img, |s| {
        s.object_view_box = inset(0.0, 5.0, 0.0, 5.0).into()
    });
    assert_eq!(size_of(&b), (30.0, 20.0));
}

#[test]
fn object_view_box_empty_outside_and_broken_cases() {
    // An empty view box (offsets that overlap) has no area: a lone width still applies and
    // the height is the (empty) natural height.
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = inset(0.0, 60.0, 0.0, 0.0).into();
    });
    assert_eq!(size_of(&b), (0.0, 20.0));
    let b = img_box(Some((40, 20)), |s| {
        s.object_view_box = inset(0.0, 60.0, 0.0, 0.0).into();
        s.width = LPA::Px(10.0);
    });
    assert_eq!(size_of(&b), (10.0, 20.0));
    // A view box that starts outside the image keeps its own size for layout.
    let b = img_box(Some((20, 10)), |s| {
        s.object_view_box = Some(ObjectViewBox::Xywh {
            x: LP::Px(-5.0),
            y: LP::Px(0.0),
            width: LP::Px(10.0),
            height: LP::Px(10.0),
        })
        .into();
    });
    assert_eq!(size_of(&b), (10.0, 10.0));
    // A broken image has no natural size: the property has no effect.
    let b = img_box(None, |s| {
        s.object_view_box = inset(0.0, 10.0, 0.0, 0.0).into();
    });
    assert_eq!(size_of(&b), (0.0, 0.0));
}

// ------------------------------------------------ `<canvas>` (HTML §4.12.5)

/// Creates a `<canvas>` under `parent` with `style`, setting the given attributes.
fn canvas(d: &mut Doc, parent: NodeId, style: ComputedStyle, attrs: &[(&str, &str)]) -> NodeId {
    let c = d.el(parent, "canvas", style);
    for (name, value) in attrs {
        assert!(d.doc.set_attribute(c, name, *value));
    }
    c
}

/// Lays out a scripted `<canvas>` block in the body with the given attributes and style edits,
/// returning its box.
fn canvas_box(attrs: &[(&str, &str)], f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    d.styles.set_scripting(true);
    let (_, body) = d.html_body();
    let mut s = block();
    f(&mut s);
    let c = canvas(&mut d, body, s, attrs);
    let t = d.layout();
    get(&t, c).clone()
}

#[test]
fn canvas_is_replaced_with_attribute_dimensions_and_css_sizing() {
    // The intrinsic size is the attribute pair, 300 x 150 by default.
    let b = canvas_box(&[], |_| {});
    assert_eq!(size_of(&b), (300.0, 150.0));
    assert_eq!(
        b.replaced.as_ref().and_then(|r| r.canvas_size),
        Some((300, 150))
    );
    assert!(b.replaced.as_ref().is_some_and(|r| r.image.is_none()));
    let b = canvas_box(&[("width", "200"), ("height", "100")], |_| {});
    assert_eq!(size_of(&b), (200.0, 100.0));
    // HTML integer parsing: surrounding white space, an optional `+` and trailing text are
    // accepted; a missing, negative or non-numeric value uses the default.
    let b = canvas_box(&[("width", " 60px "), ("height", "+30")], |_| {});
    assert_eq!(size_of(&b), (60.0, 30.0));
    let b = canvas_box(&[("width", "abc"), ("height", "-5")], |_| {});
    assert_eq!(size_of(&b), (300.0, 150.0));
    // CSS sizes as for an `<img>`: one side given keeps the natural ratio, min/max and
    // `aspect-ratio` apply.
    let b = canvas_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(120.0)
    });
    assert_eq!(size_of(&b), (120.0, 60.0));
    let b = canvas_box(&[("width", "200"), ("height", "100")], |s| {
        s.height = LPA::Px(40.0)
    });
    assert_eq!(size_of(&b), (80.0, 40.0));
    let b = canvas_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(500.0);
        s.max_width = LPA::Px(150.0);
    });
    assert_eq!(size_of(&b), (150.0, 75.0));
    let b = canvas_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(80.0);
        s.aspect_ratio_auto = false;
        s.aspect_ratio = Some(1.0);
    });
    assert_eq!(size_of(&b), (80.0, 80.0));
    // A zero side gives no natural ratio (as for an image with no area).
    let b = canvas_box(&[("width", "0"), ("height", "10")], |_| {});
    assert_eq!(size_of(&b), (0.0, 10.0));
    let b = canvas_box(&[("width", "0"), ("height", "10")], |s| {
        s.width = LPA::Px(20.0)
    });
    assert_eq!(size_of(&b), (20.0, 10.0));
    let b = canvas_box(&[("width", "50%"), ("height", "25%")], |_| {});
    assert_eq!(size_of(&b), (50.0, 25.0));
}

#[test]
fn canvas_fallback_content_is_laid_out_without_scripting() {
    // Inline canvas (the default display) is an ordinary inline element: its text fallback is
    // on the line.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = canvas(
        &mut d,
        body,
        inline(),
        &[("width", "200"), ("height", "100")],
    );
    d.text(c, "fallback");
    let t = d.layout();
    let lines: String = get(&t, body)
        .lines
        .iter()
        .flat_map(|l| l.fragments.iter().map(|f| f.text.as_ref()))
        .collect();
    assert!(lines.contains("fallback"), "fallback text: {lines:?}");
    assert!(
        t.root.as_ref().and_then(|r| find_any(r, c)).is_none(),
        "an inline canvas generates no box of its own"
    );

    // A block canvas is an ordinary block container around its fallback children, which size
    // it.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let c = canvas(
        &mut d,
        body,
        ComputedStyle {
            width: LPA::Px(120.0),
            ..block()
        },
        &[("width", "200"), ("height", "100")],
    );
    let fallback = d.el(
        c,
        "p",
        ComputedStyle {
            width: LPA::Px(40.0),
            height: LPA::Px(20.0),
            ..block()
        },
    );
    d.text(fallback, "fallback");
    let t = d.layout();
    let cb = get(&t, c);
    assert!(cb.replaced.is_none());
    assert_eq!(size_of(cb), (120.0, 20.0), "sized by the fallback content");
    let fb = get_any(&t, fallback);
    assert_eq!(size_of(fb), (40.0, 20.0));
    assert_eq!(fb.dimensions.content.y, cb.dimensions.content.y);
}

#[test]
fn canvas_children_are_not_laid_out_when_scripting_is_enabled() {
    for inline_canvas in [true, false] {
        let mut d = Doc::new();
        d.styles.set_scripting(true);
        let (_, body) = d.html_body();
        let style = if inline_canvas {
            inline()
        } else {
            ComputedStyle {
                width: LPA::Px(120.0),
                ..block()
            }
        };
        let c = canvas(&mut d, body, style, &[("width", "200"), ("height", "100")]);
        let fallback = d.el(c, "p", sized(20.0));
        d.text(fallback, "fallback");
        let t = d.layout();
        let cb = get_any(&t, c);
        assert!(cb.replaced.is_some());
        assert_eq!(
            cb.replaced.as_ref().and_then(|r| r.canvas_size),
            Some((200, 100))
        );
        assert!(
            t.root
                .as_ref()
                .and_then(|r| find_any(r, fallback))
                .is_none(),
            "fallback is not laid out"
        );
        if inline_canvas {
            assert_eq!(cb.kind, BoxKind::InlineBlock);
            assert_eq!(size_of(cb), (200.0, 100.0));
        } else {
            // Width 120 with height auto takes the natural ratio (200 x 100).
            assert_eq!(size_of(cb), (120.0, 60.0));
        }
        let texts: String = get(&t, body)
            .lines
            .iter()
            .flat_map(|l| l.fragments.iter().map(|f| f.text.as_ref()))
            .collect();
        assert!(!texts.contains("fallback"), "line text: {texts:?}");
    }
}

// ------------------------------------------------ `<video>` (HTML §4.8.6)

/// Creates a `<video>` under `parent` with `style`, setting the given attributes.
fn video(d: &mut Doc, parent: NodeId, style: ComputedStyle, attrs: &[(&str, &str)]) -> NodeId {
    let v = d.el(parent, "video", style);
    for (name, value) in attrs {
        assert!(d.doc.set_attribute(v, name, *value));
    }
    v
}

/// Lays out a block `<video>` in the body with the given attributes and style edits,
/// returning its box.
fn video_box(attrs: &[(&str, &str)], f: impl FnOnce(&mut ComputedStyle)) -> LayoutBox {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let mut s = block();
    f(&mut s);
    let v = video(&mut d, body, s, attrs);
    let t = d.layout();
    get(&t, v).clone()
}

#[test]
fn video_is_replaced_with_attribute_dimensions_and_css_sizing() {
    // The intrinsic size is the attribute pair, 300 x 150 by default.
    let b = video_box(&[], |_| {});
    assert_eq!(size_of(&b), (300.0, 150.0));
    assert_eq!(
        b.replaced.as_ref().and_then(|r| r.canvas_size),
        Some((300, 150))
    );
    assert!(b.replaced.as_ref().is_some_and(|r| r.image.is_none()));
    let b = video_box(&[("width", "200"), ("height", "100")], |_| {});
    assert_eq!(size_of(&b), (200.0, 100.0));
    // HTML non-negative integer parsing: surrounding white space, an optional `+` and trailing
    // text are accepted; a missing, negative or non-numeric value uses the default.
    let b = video_box(&[("width", " 60px "), ("height", "+30")], |_| {});
    assert_eq!(size_of(&b), (60.0, 30.0));
    let b = video_box(&[("width", "abc"), ("height", "-5")], |_| {});
    assert_eq!(size_of(&b), (300.0, 150.0));
    // CSS sizes as for an `<img>`: one side given keeps the natural ratio, min/max and
    // `aspect-ratio` apply.
    let b = video_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(120.0)
    });
    assert_eq!(size_of(&b), (120.0, 60.0));
    let b = video_box(&[("width", "200"), ("height", "100")], |s| {
        s.height = LPA::Px(40.0)
    });
    assert_eq!(size_of(&b), (80.0, 40.0));
    let b = video_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(500.0);
        s.max_width = LPA::Px(150.0);
    });
    assert_eq!(size_of(&b), (150.0, 75.0));
    let b = video_box(&[("width", "200"), ("height", "100")], |s| {
        s.width = LPA::Px(80.0);
        s.aspect_ratio_auto = false;
        s.aspect_ratio = Some(1.0);
    });
    assert_eq!(size_of(&b), (80.0, 80.0));
    // A zero side gives no natural ratio (as for an image with no area).
    let b = video_box(&[("width", "0"), ("height", "10")], |_| {});
    assert_eq!(size_of(&b), (0.0, 10.0));
    let b = video_box(&[("width", "0"), ("height", "10")], |s| {
        s.width = LPA::Px(20.0)
    });
    assert_eq!(size_of(&b), (20.0, 10.0));
    let b = video_box(&[("width", "50%"), ("height", "25%")], |_| {});
    assert_eq!(size_of(&b), (50.0, 25.0));
}

#[test]
fn video_with_poster_keeps_its_attribute_intrinsic_size() {
    // A decoded poster is what shows, but the intrinsic size still comes from the attributes
    // (default 300 x 150), not from the poster image.
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let v = video(&mut d, body, block(), &[]);
    let mut images = ImageMap::new();
    images.insert(v, crate::ImageEntry::loaded(image(20, 10), 1.0));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, v);
    assert_eq!(size_of(b), (300.0, 150.0));
    let r = b.replaced.as_ref().expect("replaced");
    assert_eq!(r.canvas_size, Some((300, 150)));
    assert_eq!(
        r.image.as_ref().map(|i| (i.width(), i.height())),
        Some((20, 10))
    );

    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let v = video(
        &mut d,
        body,
        block(),
        &[("width", "200"), ("height", "100")],
    );
    let mut images = ImageMap::new();
    images.insert(v, crate::ImageEntry::loaded(image(20, 10), 1.0));
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, v);
    assert_eq!(size_of(b), (200.0, 100.0));
    assert_eq!(
        b.replaced.as_ref().and_then(|r| r.canvas_size),
        Some((200, 100))
    );
}

#[test]
fn video_children_and_fallback_content_are_not_laid_out() {
    for inline_video in [true, false] {
        let mut d = Doc::new();
        let (_, body) = d.html_body();
        let style = if inline_video {
            inline()
        } else {
            ComputedStyle {
                width: LPA::Px(120.0),
                ..block()
            }
        };
        let v = video(&mut d, body, style, &[("width", "200"), ("height", "100")]);
        let fallback = d.el(v, "p", sized(20.0));
        d.text(fallback, "fallback");
        let t = d.layout();
        let vb = get_any(&t, v);
        assert!(vb.replaced.is_some());
        assert_eq!(
            vb.replaced.as_ref().and_then(|r| r.canvas_size),
            Some((200, 100))
        );
        assert!(
            t.root
                .as_ref()
                .and_then(|r| find_any(r, fallback))
                .is_none(),
            "fallback is not laid out"
        );
        if inline_video {
            assert_eq!(vb.kind, BoxKind::InlineBlock);
            assert_eq!(size_of(vb), (200.0, 100.0));
        } else {
            // Width 120 with height auto takes the natural ratio (200 x 100).
            assert_eq!(size_of(vb), (120.0, 60.0));
        }
        let texts: String = get(&t, body)
            .lines
            .iter()
            .flat_map(|l| l.fragments.iter().map(|f| f.text.as_ref()))
            .collect();
        assert!(!texts.contains("fallback"), "line text: {texts:?}");
    }
}

#[test]
fn video_hostile_dimension_attributes_are_bounded() {
    let long = "9".repeat(10_000);
    let b = video_box(&[("width", &long), ("height", &long)], |_| {});
    let (w, h) = size_of(&b);
    assert!(w.is_finite() && h.is_finite());
    assert!(w > 0.0 && h > 0.0);
    assert!(w <= 1e9 && h <= 1e9);
    // Trailing text, sign and white space are bounded too and never panic.
    let b = video_box(
        &[("width", &" ".repeat(4096)), ("height", "+\u{0}999")],
        |_| {},
    );
    let (w, h) = size_of(&b);
    assert!(w.is_finite() && h.is_finite());
    assert!(w <= 1e9 && h <= 1e9);
}

#[test]
fn flex_replaced_item_height_stretch_transfers_ratio_to_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let flex = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Flex,
            width: LPA::Px(200.0),
            height: LPA::Px(100.0),
            ..block()
        },
    );
    let mut s = block();
    s.replaced = true;
    s.flex_grow = 0.0;
    s.flex_shrink = 0.0;
    s.size_keywords = lode_css::SizeKeywords {
        height: lode_css::SizeKeyword::Stretch,
        ..Default::default()
    }
    .into();
    let img = d.el(flex, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, image(10, 10).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, img);
    // The stretched cross size (100px) transfers through the 1:1 ratio to the width.
    assert_eq!(b.dimensions.content.width, 100.0);
    assert_eq!(b.dimensions.content.height, 100.0);
}

#[test]
fn grid_replaced_item_height_stretch_transfers_ratio_to_width() {
    let mut d = Doc::new();
    let (_, body) = d.html_body();
    let grid = d.el(
        body,
        "div",
        ComputedStyle {
            display: Display::Grid,
            grid_template_rows: vec![lode_css::TrackSize {
                min: lode_css::TrackBreadth::Length(LP::Px(60.0)),
                max: lode_css::TrackBreadth::Length(LP::Px(60.0)),
            }],
            grid_template_columns: vec![lode_css::TrackSize {
                min: lode_css::TrackBreadth::Length(LP::Px(60.0)),
                max: lode_css::TrackBreadth::Length(LP::Px(60.0)),
            }],
            ..block()
        },
    );
    let mut s = block();
    s.replaced = true;
    s.size_keywords = lode_css::SizeKeywords {
        height: lode_css::SizeKeyword::Stretch,
        ..Default::default()
    }
    .into();
    let img = d.el(grid, "img", s);
    let mut images = ImageMap::new();
    images.insert(img, image(10, 10).into());
    let t = layout_images(&d.doc, &d.styles, &FakeText, VIEWPORT, None, &images);
    let b = get(&t, img);
    assert_eq!(b.dimensions.content.width, 60.0);
    assert_eq!(b.dimensions.content.height, 60.0);
}
