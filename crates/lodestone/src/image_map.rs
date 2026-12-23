//! Client-side image maps. Resolve only the DOM target here. The page and
//! frame link handlers remain responsible for URL and download policy.
use crate::boxes::Boxes;
use lode_dom::{Document, NodeId};
use lode_layout::LayoutTree;

const MAX_NODES: usize = 16_384;
const MAX_COORD_BYTES: usize = 65_536;
const MAX_NUMBERS: usize = 2048;

pub(crate) fn area_at(
    doc: &Document,
    layout: &LayoutTree,
    boxes: &Boxes,
    image: NodeId,
    (x, y): (f32, f32),
) -> Option<NodeId> {
    let img = doc.element(image)?;
    if img.name != "img" || !doc.is_html_element(image) {
        return None;
    }
    let name = img.attr("usemap")?.strip_prefix('#')?;
    if name.is_empty() || name.len() > 1024 {
        return None;
    }
    let at = boxes.first(layout, image)?;
    let b = boxes.path(layout, at).last()?;
    let d = &b.dimensions;
    let x = x - d.border.left - d.padding.left;
    let y = y - d.border.top - d.padding.top;
    if !(0.0..d.content.width).contains(&x) || !(0.0..d.content.height).contains(&y) {
        return None;
    }
    let map = doc
        .tree_descendants(doc.tree_root(image))
        .take(MAX_NODES)
        .find(|&n| {
            doc.is_html_element(n)
                && doc.is_element(n, "map")
                && doc.element(n).and_then(|e| e.attr("name")) == Some(name)
        })?;
    let mut budget = MAX_COORD_BYTES;
    for n in doc.tree_descendants(map).take(MAX_NODES) {
        if !doc.is_html_element(n) || !doc.is_element(n, "area") {
            continue;
        }
        let el = doc.element(n)?;
        let coords = el.attr("coords").unwrap_or("");
        let shape = el.attr("shape").unwrap_or("");
        budget = budget.checked_sub(coords.len() + shape.len())?;
        // A matching area with no href masks any later area.
        if contains(shape, coords, f64::from(x), f64::from(y)) {
            return (!doc.inert(n)).then_some(n);
        }
    }
    None
}

fn contains(shape: &str, coords: &str, x: f64, y: f64) -> bool {
    if shape.eq_ignore_ascii_case("default") {
        return true;
    }
    let mut values = Vec::new();
    for token in coords
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
    {
        let Ok(value) = token.parse::<f32>() else {
            return false;
        };
        if !value.is_finite() || values.len() == MAX_NUMBERS {
            return false;
        }
        values.push(f64::from(value));
    }
    match shape.to_ascii_lowercase().as_str() {
        "circle" | "circ" => match values[..] {
            [cx, cy, r, ..] => r > 0. && (x - cx).hypot(y - cy) <= r,
            _ => false,
        },
        "poly" | "polygon" => {
            let pairs = values.chunks_exact(2);
            if pairs.len() < 3 {
                return false;
            }
            let mut inside = false;
            let mut prev = pairs.clone().next_back().unwrap();
            for point in pairs {
                let (ax, ay) = (prev[0], prev[1]);
                let (bx, by) = (point[0], point[1]);
                let cross = (x - ax) * (by - ay) - (y - ay) * (bx - ax);
                if cross == 0.
                    && (ax.min(bx)..=ax.max(bx)).contains(&x)
                    && (ay.min(by)..=ay.max(by)).contains(&y)
                {
                    return true;
                }
                if (ay > y) != (by > y) && (cross < 0.) == (by > ay) {
                    inside = !inside;
                }
                prev = point;
            }
            inside
        }
        _ => match values[..] {
            [a, b, c, d, ..] => {
                (a.min(c)..=a.max(c)).contains(&x) && (b.min(d)..=b.max(d)).contains(&y)
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_cover_edges_and_ignore_extra_coordinates() {
        assert!(contains("rEcT", "20,30, 2,1", 2., 8.));
        assert!(contains("CIRCLE", "8 8 4", 8., 12.));
        assert!(!contains("circle", "8,8,-4", 8., 8.));
        assert!(contains("poly", "0,0 20,0 0,20 7", 10., 10.));
        assert!(!contains("polygon", "0,0 20,0 0,20", 15., 15.));
        assert!(!contains("polygon", "0,0 20,0 0,inf", 1., 1.));
        assert!(!contains("poly", &"1,2,".repeat(1025), 1., 2.));
    }
}
