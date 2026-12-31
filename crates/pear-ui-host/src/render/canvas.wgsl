struct Frame {
    origin: vec2f,
    resolution: vec2f,
    target_size: vec2f,
    time: f32,
    opacity: f32,
    params: vec4f,
    clip: vec4f,
    linear_out: f32,
}
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var image_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex fn canvas_vertex(@location(0) v: vec4f) -> Vertex {
    let pos = (frame.origin + v.xy * frame.resolution) / frame.target_size;
    return Vertex(vec4f(pos * vec2f(2, -2) + vec2f(-1, 1), 0, 1), v.zw);
}

@fragment fn canvas_fragment(v: Vertex) -> @location(0) vec4f {
    let color = shade(v.uv);
    if any(v.position.xy < frame.clip.xy) || any(v.position.xy >= frame.clip.zw) {
        discard;
    }
    var rgb = clamp(color.rgb, vec3f(0), vec3f(1));
    if frame.linear_out != 0.0 {
        rgb = select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
    }
    let a = clamp(color.a, 0.0, 1.0) * frame.opacity;
    return vec4f(rgb * a, a);
}
