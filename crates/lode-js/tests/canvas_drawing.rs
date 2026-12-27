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

/// A gradient is mapped by the matrix at the time of drawing, not at that of its creation.
#[test]
fn gradients_follow_the_matrix_they_are_drawn_with() {
    let out = run(
        "const c=make(100,10);const f=c.createLinearGradient(0,0,10,0);\
         f.addColorStop(0,'red');f.addColorStop(.5,'red');f.addColorStop(.5,'blue');\
         c.fillStyle=f;c.translate(50,0);c.fillRect(-50,0,100,10);\
         const g2=c.createLinearGradient(1,1,1,1);g2.addColorStop(0,'lime');\
         c.fillStyle=g2;c.fillRect(-50,0,100,10);\
         return [at(5,5,c),at(52,5,c),at(58,5,c),at(95,5,c)].join('|')",
    );
    assert_eq!(out, "255,0,0,255|255,0,0,255|0,0,255,255|0,0,255,255");
}

/// The shadow of what is outside the canvas can be on it, and has the clip and the operation.
#[test]
fn shadows_are_drawn_for_shapes_outside_the_canvas() {
    let out = run(
        "const c=make(20,20);c.shadowColor='red';c.shadowOffsetX=100;\
         c.fillRect(-100,0,10,20);const a=at(5,5,c)+'|'+at(15,5,c);\
         const e=make(20,20);e.shadowColor='red';e.shadowOffsetX=100;\
         e.beginPath();e.rect(0,0,5,20);e.clip();e.fillRect(-100,0,20,20);\
         return a+'|'+at(2,5,e)+'|'+at(10,5,e)",
    );
    assert_eq!(out, "255,0,0,255|0,0,0,0|255,0,0,255|0,0,0,0");
}

#[test]
fn strokes_are_made_before_the_matrix_applies() {
    let out = run(
        "const c=make(100,100);c.lineWidth=2;c.scale(1,20);c.beginPath();\
         c.moveTo(0,2);c.lineTo(100,2);c.stroke();\
         return [at(50,15,c),at(50,25,c),at(50,55,c),at(50,65,c)].join('|')",
    );
    assert_eq!(out, "0,0,0,0|0,0,0,255|0,0,0,255|0,0,0,0");
}

#[test]
fn what_depends_on_the_element_is_resolved_when_it_is_set() {
    let out = run(
        "const c=make(4,4);document.body.append(c.canvas);const s=c.canvas.style;\
         c.fillStyle='currentColor';c.font='2em serif';const f=c.fillStyle;\
         c.fillStyle='nothing';c.save();c.letterSpacing='1EM';\
         return [f,c.fillStyle,c.letterSpacing,c.font.endsWith('px serif')].join('|')",
    );
    assert_eq!(out, "#000000|#000000|1em|true");
}

#[test]
fn methods_check_their_arguments() {
    let out = run(
        "const name=f=>{try{f();return 'none'}catch(e){return e.name}};\
         const p=new Path2D;\
         return [()=>g.moveTo(1),()=>g.fillRect(1,2,3),()=>g.arc(1,2,3,4),()=>g.setTransform(1),\
         ()=>g.setTransform(),()=>g.isPointInPath(1),()=>g.isPointInPath(1,2,'odd'),\
         ()=>g.isPointInPath({},1,2),()=>g.fill('odd'),()=>g.stroke({}),()=>g.drawImage(null,0,0),\
         ()=>g.getImageData(NaN,0,1,1),()=>g.arc(0,0,-1,0,NaN),\
         ()=>g.arcTo(0,0,1,1,-1),()=>new ImageData(new Uint8Array(4),1),\
         ()=>g.canvas.getContext()].map(name).join()",
    );
    let t = "TypeError";
    assert_eq!(
        out,
        format!("{t},{t},{t},{t},none,{t},{t},{t},{t},{t},{t},{t},none,IndexSizeError,{t},{t}")
    );
}

#[test]
fn text_fits_its_widest_width() {
    let out = run(
        "const c=make(200,40);c.font='30px sans-serif';const w=c.measureText('MMMM').width;\
         c.fillText('MMMM',0,30,w/2);const d=c.getImageData(0,0,200,40).data;let last=0;\
         for(let i=3;i<d.length;i+=4)if(d[i]&&(i>>2)%200>last)last=(i>>2)%200;\
         const e=make(200,40);e.fillText('M',0,30,0);\
         return [last>w/4,last<=w/2+1,e.getImageData(0,0,200,40).data.every(v=>!v)].join()",
    );
    assert_eq!(out, "true,true,true");
}

#[test]
fn a_context_without_alpha_starts_black() {
    let out = run(
        "const c=document.createElement('canvas');const o=c.getContext('2d',{alpha:false});\
         const a=at(1,1,o);o.fillStyle='red';o.fillRect(0,0,9,9);o.clearRect(0,0,5,5);\
         return [a,at(1,1,o),at(7,7,o),o.getContextAttributes().alpha].join('|')",
    );
    assert_eq!(out, "0,0,0,255|0,0,0,255|255,0,0,255|false");
}

/// A copy of an `ImageBitmap` has its pixels, and one that moves takes them along.
#[test]
fn bitmaps_and_canvases_can_be_cloned_and_moved() {
    let out = run("const o=new OffscreenCanvas(3,2),c=o.getContext('2d');\
         c.fillStyle='red';c.fillRect(0,0,3,2);c.lineWidth=5;const b=o.transferToImageBitmap();\
         const copy=structuredClone([b,b]);const moved=structuredClone(b,{transfer:[b]});\
         g.drawImage(moved,0,0);const n=new OffscreenCanvas(7,8);\
         const m=structuredClone({n},{transfer:[n]}).n;\
         const name=f=>{try{f();return 'none'}catch(e){return e.name}};\
         return [copy[0]===copy[1],copy[0].width,b.width,at(1,1),at(3,3),c.lineWidth,\
         o.width,m.width,m.height,n.width,name(()=>structuredClone(b)),name(()=>structuredClone(m)),\
         name(()=>n.getContext('2d')),name(()=>structuredClone(o,{transfer:[o]})),\
         name(()=>structuredClone(1,{transfer:[m,m]}))].join('|')");
    assert_eq!(
        out,
        "true|3|0|255,0,0,255|0,0,0,0|5|3|7|8|0|DataCloneError|DataCloneError|InvalidStateError|\
         InvalidStateError|DataCloneError"
    );
}
