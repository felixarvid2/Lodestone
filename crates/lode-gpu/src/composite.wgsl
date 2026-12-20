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
// Every tile is drawn through a mask (bind group 1) whose texel (0, 0) lies at the target pixel
// `mask_origin`: its alpha multiplies the tile's texel. A tile without one gets a 1 x 1 opaque
// mask; a scroll layer inside a rounded box gets the box's coverage.

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) opacity: f32,
    @location(2) @interpolate(flat) mask_origin: vec2<f32>,
}

@vertex
fn vs(
    @builtin(vertex_index) v: u32,
    @location(0) rect: vec4<f32>,
    @location(1) target_size: vec2<f32>,
    @location(2) affine: vec4<f32>,
    @location(3) shift_alpha: vec3<f32>,
    @location(4) mask_origin: vec2<f32>,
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
    out.mask_origin = mask_origin;
    return out;
}

@group(0) @binding(0) var tile: texture_2d<f32>;
@group(1) @binding(0) var mask: texture_2d<f32>;

fn texel(in: Out) -> vec4<f32> {
    let p = textureLoad(tile, vec2<i32>(floor(in.uv)), 0) * in.opacity;
    let last = vec2<i32>(textureDimensions(mask)) - vec2<i32>(1);
    let m = clamp(vec2<i32>(floor(in.pos.xy - in.mask_origin)), vec2<i32>(0), last);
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
