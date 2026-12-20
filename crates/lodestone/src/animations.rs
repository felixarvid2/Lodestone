//! Animated image frames (`<img>` and `background-image` GIFs; see [`lode_image::LoopCount`]).
//!
//! Time comes only from [`crate::View::pump`]'s `now`; nothing reads the clock. Each pump after
//! its rendering update scans the page's display list for animated images that are painted now
//! ([`lode_paint::DisplayItem::Image`], [`lode_paint::DisplayItem::BackgroundImage`]): an image
//! whose box generates no display item (`display: none`, the `hidden` attribute, a removed
//! element, nested in a hidden iframe) or whose box is not painted (`visibility: hidden`,
//! `opacity: 0`) is not in the list, so it schedules nothing. The decoded image is shared
//! (`Arc<lode_image::DecodedImage>`) by every display item that paints it, so the shown frame is
//! stored there ([`lode_image::DecodedImage::set_current_frame`]): a frame change needs no
//! restyle and no layout, and the display list stays as it is; [`crate::View::render`] paints
//! the new frame. The engine has no damage rectangles: the embedder repaints a whole frame, as
//! for every `FrameInvalidated`.
//!
//! An animated image starts its clock at the first tick that finds it painted (frame 0, one
//! frame later `next_wakeup` asks for the pump that shows frame 1). While any painted image has
//! a next frame, `next_wakeup` is at most the earliest of those frame changes; a finite
//! animation that played all its loops rests on its last frame and schedules nothing. An image
//! that stops being painted loses its clock and starts again from its first frame when it is
//! painted again (a deviation from browsers, which pause and resume). Frame documents paint
//! their images into the page's display list, so an animated image inside an `<iframe>` has its
//! frame advanced by the page's tick.

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Instant;

use lode_image::DecodedImage;

/// The animation clocks of the animated images painted now, kept per page.
#[derive(Default)]
pub(crate) struct ImageAnimations {
    /// The start instant of each painted animated image, by the address of its decoded image.
    /// The weak pointer tells a live image from a new one that reused a freed address.
    clocks: HashMap<usize, (Weak<DecodedImage>, Instant)>,
}

impl ImageAnimations {
    /// Advances the frames of the animated images in the display list `items` to `now`. Returns
    /// whether any shown frame changed (the caller invalidates the frame) and when the next
    /// frame change is due (`None` when no painted image animates on).
    pub(crate) fn tick(
        &mut self,
        items: &[lode_paint::DisplayItem],
        now: Instant,
    ) -> (bool, Option<Instant>) {
        let mut shown: HashMap<usize, &Arc<DecodedImage>> = HashMap::new();
        for item in items {
            let image = match item {
                lode_paint::DisplayItem::Image { image, .. }
                | lode_paint::DisplayItem::ImageView { image, .. }
                | lode_paint::DisplayItem::BackgroundImage { image, .. } => image,
                _ => continue,
            };
            if image.is_animated() {
                shown.entry(Arc::as_ptr(image) as usize).or_insert(image);
            }
        }
        self.clocks.retain(|key, _| shown.contains_key(key));
        let mut changed = false;
        let mut wake: Option<Instant> = None;
        for (key, image) in shown {
            let start = match self.clocks.get(&key) {
                Some((weak, at))
                    if weak.as_ptr() == Arc::as_ptr(image) && weak.strong_count() > 0 =>
                {
                    *at
                }
                _ => {
                    self.clocks.insert(key, (Arc::downgrade(image), now));
                    now
                }
            };
            let elapsed = now.saturating_duration_since(start);
            if let Some((index, remaining)) = image.animation_frame_at(elapsed) {
                changed |= image.set_current_frame(index);
                if let Some(d) = remaining
                    && let Some(at) = now.checked_add(d)
                {
                    wake = Some(wake.map_or(at, |w: Instant| w.min(at)));
                }
            }
        }
        (changed, wake)
    }
}
