// Device-pixel bounds clipped to the tile by the raster worker.
struct Vertex {
    @builtin(position) pos: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
}

@vertex
fn vs(@builtin(vertex_index) n: u32,
      @location(0) bounds: vec4<f32>,
      @location(1) color: vec4<f32>) -> Vertex {
    let vertices = array<vec2<f32>, 6>(
        bounds.xy, bounds.zy, bounds.xw,
        bounds.xw, bounds.zy, bounds.zw);
    return Vertex(vec4<f32>(vertices[n], 0., 1.), color);
}

@fragment
fn fs(in: Vertex) -> @location(0) vec4<f32> {
    return in.color;
}
