// Places one premultiplied tile per instance on the target, texel for texel.
//
// A tile covers the target rectangle `rect` (x, y, width, height in target pixels, x and y
// whole numbers); `target` is the target's size. The fragment reads the texel under its own
// pixel with `textureLoad`, so there is no filtering and an integer scroll offset gives the
// same bytes as painting the page at that offset.

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) origin: vec2<f32>,
}

@vertex
fn vs(
    @builtin(vertex_index) v: u32,
    @location(0) rect: vec4<f32>,
    @location(1) target_size: vec2<f32>,
) -> Out {
    // Two triangles: (0,0) (1,0) (0,1) / (0,1) (1,0) (1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[v];
    let p = rect.xy + c * rect.zw;
    var out: Out;
    out.pos = vec4<f32>(p.x / target_size.x * 2.0 - 1.0, 1.0 - p.y / target_size.y * 2.0, 0.0, 1.0);
    out.origin = rect.xy;
    return out;
}

@group(0) @binding(0) var tile: texture_2d<f32>;

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(floor(in.pos.xy - in.origin));
    return textureLoad(tile, texel, 0);
}
