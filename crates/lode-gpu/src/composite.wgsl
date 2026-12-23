// Places one premultiplied tile per instance on the target, texel for texel.
//
// A tile covers the target rectangle `rect` (x, y, width, height in target pixels, x and y
// whole numbers); `target` is the target's size. The fragment reads the texel under its own
// pixel with `textureLoad`, so there is no filtering and an integer scroll offset gives the
// same bytes as painting the page at that offset.
//
// A motion layer's tiles are placed through `affine` (a 2 x 2 matrix) and `shift_alpha.xy`, and
// multiplied by its opacity `shift_alpha.z`; other tiles get the identity, no shift and 1.
//
// A rounded clip uses the mask in bind group 1. Its origin in the target is
// mask_data.xy. Other tiles have mask_data.z == 0 and skip the mask lookup.

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) opacity: f32,
    @location(2) @interpolate(flat) mask_data: vec3<f32>,
    @location(3) @interpolate(flat) row0: vec4<f32>,
    @location(4) @interpolate(flat) row1: vec4<f32>,
    @location(5) @interpolate(flat) row2: vec4<f32>,
    @location(6) @interpolate(flat) row3: vec4<f32>,
    @location(7) @interpolate(flat) row4: vec4<f32>,
    @location(8) @interpolate(flat) row5: vec4<f32>,
}

@vertex
fn vs(
    @builtin(vertex_index) v: u32,
    @location(0) rect: vec4<f32>,
    @location(1) target_size: vec2<f32>,
    @location(2) affine: vec4<f32>,
    @location(3) shift_alpha: vec3<f32>,
    @location(4) mask_data: vec3<f32>,
    @location(5) row0: vec4<f32>,
    @location(6) row1: vec4<f32>,
    @location(7) row2: vec4<f32>,
    @location(8) row3: vec4<f32>,
    @location(9) row4: vec4<f32>,
    @location(10) row5: vec4<f32>,
) -> Out {
    // Two triangles: (0,0) (1,0) (0,1) / (0,1) (1,0) (1,1).
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
    );
    let c = corners[v];
    let local = rect.xy + c * rect.zw;
    let p = mat2x2<f32>(affine.xy, affine.zw) * local + shift_alpha.xy;
    var out: Out;
    out.pos = vec4<f32>(p.x / target_size.x * 2.0 - 1.0, 1.0 - p.y / target_size.y * 2.0, 0.0, 1.0);
    out.uv = c * rect.zw;
    out.opacity = shift_alpha.z;
    out.mask_data = mask_data;
    out.row0 = row0;
    out.row1 = row1;
    out.row2 = row2;
    out.row3 = row3;
    out.row4 = row4;
    out.row5 = row5;
    return out;
}

@group(0) @binding(0) var tile: texture_2d<f32>;
@group(1) @binding(0) var mask: texture_2d<f32>;

fn texel(in: Out) -> vec4<f32> {
    let raw = textureLoad(tile, vec2<i32>(floor(in.uv)), 0);
    // Each primitive clamps independently to the premultiplied range.
    let hi = vec3<f32>(raw.a);
    let lo = vec3<f32>(0.0);
    let rgb = vec3<f32>(dot(in.row0, raw), dot(in.row1, raw), dot(in.row2, raw));
    let mid = vec4<f32>(round(clamp(rgb, lo, hi) * 255.0) / 255.0, raw.a);
    let final_rgb = vec3<f32>(dot(in.row3, mid), dot(in.row4, mid), dot(in.row5, mid));
    let p = vec4<f32>(clamp(final_rgb, lo, hi), raw.a) * in.opacity;
    // The flag is flat over the whole tile. Even a 1 x 1 clip may be translucent.
    if in.mask_data.z == 0.0 {
        return p;
    }
    let last = vec2<i32>(textureDimensions(mask)) - vec2<i32>(1);
    let m = clamp(vec2<i32>(floor(in.pos.xy - in.mask_data.xy)), vec2<i32>(0), last);
    return p * textureLoad(mask, m, 0).a;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    return texel(in);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

// For an sRGB target, which encodes what the shader writes: the tiles hold sRGB values, so
// they are decoded first and the stored bytes come out the same (up to rounding). Translucent
// texels are then blended in linear light, unlike the CPU rasterizer.
@fragment
fn fs_srgb(in: Out) -> @location(0) vec4<f32> {
    let p = texel(in);
    if p.a <= 0.0 {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(to_linear(p.rgb / p.a) * p.a, p.a);
}
