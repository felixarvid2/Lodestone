//! Compositing and image scaling of the 2D canvas, by the pixels they leave.

use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

/// Runs the body of a function with `g`, a 4 x 4 context, and `at(x, y)`, a pixel as text.
fn run(body: &str) -> String {
    let code = format!(
        "(()=>{{const make=(w,h)=>{{const c=document.createElement('canvas');\
         c.width=w;c.height=h;return c.getContext('2d')}};const g=make(4,4);\
         const at=(x,y,o=g)=>[...o.getImageData(x,y,1,1).data].join();{body}}})()"
    );
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let d = lode_html::parse_document("<!doctype html><body>").document;
            let mut c = JsContext::new(Limits::default());
            c.attach_document(Rc::new(RefCell::new(d))).unwrap();
            match c.eval(&code) {
                Ok(Value::String(s)) => s.to_string(),
                other => panic!("{other:?}"),
            }
        })
        .unwrap()
        .join()
        .unwrap()
}

/// Red in the two left columns, then blue in the two upper rows: pixels with both, only red,
/// only blue and none.
#[test]
fn every_composite_operation_combines_source_and_destination() {
    const NONE: &str = "0,0,0,0";
    const RED: &str = "255,0,0,255";
    const BLUE: &str = "0,0,255,255";
    for (op, both, red, blue) in [
        ("source-over", BLUE, RED, BLUE),
        ("source-in", BLUE, NONE, NONE),
        ("source-out", NONE, NONE, BLUE),
        ("source-atop", BLUE, RED, NONE),
        ("destination-over", RED, RED, BLUE),
        ("destination-in", RED, NONE, NONE),
        ("destination-out", NONE, RED, NONE),
        ("destination-atop", RED, NONE, BLUE),
        ("lighter", "255,0,255,255", RED, BLUE),
        ("copy", BLUE, NONE, BLUE),
        ("xor", NONE, RED, BLUE),
        ("multiply", "0,0,0,255", RED, BLUE),
        ("screen", "255,0,255,255", RED, BLUE),
        ("difference", "255,0,255,255", RED, BLUE),
        ("darken", "0,0,0,255", RED, BLUE),
    ] {
        let body = format!(
            "g.fillStyle='red';g.fillRect(0,0,2,4);g.globalCompositeOperation='{op}';\
             g.fillStyle='blue';g.fillRect(0,0,4,2);\
             return [g.globalCompositeOperation,at(0,0),at(0,3),at(3,0),at(3,3)].join('|')"
        );
        assert_eq!(run(&body), [op, both, red, blue, NONE].join("|"));
    }
}

#[test]
fn composite_operations_stay_within_the_clip_and_take_shadows_and_images() {
    // `copy` empties what the clip lets through, no more.
    let body = "g.fillStyle='red';g.fillRect(0,0,4,4);g.beginPath();g.rect(0,0,2,4);g.clip();\
        g.globalCompositeOperation='copy';g.fillStyle='blue';g.fillRect(0,0,1,1);\
        const o=make(1,1);o.fillStyle='lime';o.fillRect(0,0,1,1);\
        const first=[at(0,0),at(1,1),at(3,1)];g.drawImage(o.canvas,1,1);\
        return [...first,at(0,0),at(1,1),at(3,1)].join('|')";
    assert_eq!(
        run(body),
        "0,0,255,255|0,0,0,0|255,0,0,255|0,0,0,0|0,255,0,255|255,0,0,255"
    );
    // The operation is part of the saved state, and `clearRect` does not follow it.
    let body = "g.fillRect(0,0,4,4);g.save();g.globalCompositeOperation='destination-over';\
        g.shadowColor='red';g.shadowOffsetX=1;g.clearRect(0,0,2,2);g.fillStyle='lime';\
        g.fillRect(0,0,1,1);g.restore();\
        return [at(0,0),at(1,0),at(2,0),at(0,1),g.globalCompositeOperation].join('|')";
    assert_eq!(
        run(body),
        "0,255,0,255|255,0,0,255|0,0,0,255|0,0,0,0|source-over"
    );
}

#[test]
fn scaled_images_are_smoothed_unless_the_page_says_not_to() {
    // Columns of black and white, 16 of them, drawn in 2: each is the mean of 8.
    let stripes = "const o=make(16,16);o.fillStyle='white';o.fillRect(0,0,16,16);\
        o.fillStyle='black';for(let i=0;i<16;i+=2)o.fillRect(i,0,1,16);";
    let body = format!(
        "{stripes}g.drawImage(o.canvas,0,0,2,2);const a=at(0,0),b=at(1,1);\
         g.imageSmoothingEnabled=false;g.drawImage(o.canvas,0,0,2,2);\
         return [a,b,at(0,0),g.imageSmoothingEnabled,g.imageSmoothingQuality].join('|')"
    );
    let got = run(&body);
    let (smooth, sharp) = got.split_at(got.match_indices('|').nth(1).unwrap().0);
    for pixel in smooth.split('|') {
        let level: i32 = pixel.split(',').next().unwrap().parse().unwrap();
        assert!((124..=131).contains(&level), "{got}");
        assert!(pixel.ends_with(",255"), "{got}");
    }
    assert!(
        ["|0,0,0,255|false|low", "|255,255,255,255|false|low"].contains(&sharp),
        "{got}"
    );
    // Drawn at its own size on whole pixels an image is copied; enlarged, it has steps between.
    // The pixels next to the named part never show.
    let body = "const o=make(3,1);o.fillStyle='white';o.fillRect(1,0,1,1);o.fillStyle='red';\
        o.fillRect(0,0,1,1);o.fillRect(2,0,1,1);g.drawImage(o.canvas,0,0);\
        const same=at(1,0);g.drawImage(o.canvas,1,0,1,1,0,0,4,4);\
        const part=[at(0,0),at(3,3)];g.drawImage(o.canvas,0,0,2,1,0,0,4,4);\
        const m=at(1,0).split(',');return [same,...part,m[1]>0&&m[1]<255].join('|')";
    assert_eq!(
        run(body),
        "255,255,255,255|255,255,255,255|255,255,255,255|true"
    );
}
