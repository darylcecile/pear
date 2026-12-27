// One instanced pipeline for every shape. Positions are physical pixels and colors are
// sRGB-encoded: blending happens in sRGB space, like CSS, with premultiplied alpha.

struct Globals {
    size: vec2<f32>,
    // 1 when the target encodes sRGB itself, so the output must be linear.
    linear_out: u32,
    _pad: u32,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var mask_atlas: texture_2d<f32>;
@group(0) @binding(2) var color_atlas: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;

const QUAD: u32 = 0u;
const SHADOW: u32 = 1u;
const LINE: u32 = 2u;
const MASK: u32 = 3u;
const COLOR: u32 = 4u;

struct Instance {
    // Quad, shadow, glyph: drawn pixels x0 y0 x1 y1. Line: from and to.
    @location(0) bounds: vec4<f32>,
    // Quad, shadow: shape x0 y0 x1 y1. Glyph: atlas texels x0 y0 x1 y1.
    @location(1) shape: vec4<f32>,
    @location(2) clip: vec4<f32>,
    // Quad: radius, border. Shadow: radius, sigma. Line: width.
    @location(3) params: vec2<f32>,
    @location(4) kind: u32,
    @location(5) color: vec4<f32>,
    @location(6) border_color: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) kind: u32,
    @location(1) pixel: vec2<f32>,
    @location(2) @interpolate(flat) shape: vec4<f32>,
    @location(3) @interpolate(flat) clip: vec4<f32>,
    @location(4) @interpolate(flat) params: vec2<f32>,
    @location(5) @interpolate(flat) color: vec4<f32>,
    @location(6) @interpolate(flat) border_color: vec4<f32>,
    // Glyph: atlas texel. Line: position along and across the line.
    @location(7) local: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, inst: Instance) -> Varyings {
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u));
    var out: Varyings;
    var pixel: vec2<f32>;
    var shape = inst.shape;
    if inst.kind == LINE {
        let delta = inst.bounds.zw - inst.bounds.xy;
        let len = max(length(delta), 1e-6);
        let along = delta / len;
        let across = vec2<f32>(-along.y, along.x);
        let half_width = max(inst.params.x, 1.0) * 0.5 + 1.0;
        let u = mix(-1.0, len + 1.0, corner.x);
        let v = mix(-half_width, half_width, corner.y);
        pixel = inst.bounds.xy + along * u + across * v;
        out.local = vec2<f32>(u, v);
        shape = vec4<f32>(len, 0.0, 0.0, 0.0);
    } else {
        pixel = mix(inst.bounds.xy, inst.bounds.zw, corner);
        out.local = mix(inst.shape.xy, inst.shape.zw, corner);
    }
    out.position = vec4<f32>(pixel / globals.size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
    out.kind = inst.kind;
    out.pixel = pixel;
    out.shape = shape;
    out.clip = inst.clip;
    out.params = inst.params;
    out.color = vec4<f32>(inst.color.rgb * inst.color.a, inst.color.a);
    out.border_color = vec4<f32>(inst.border_color.rgb * inst.border_color.a, inst.border_color.a);
    return out;
}

// The exact share of the pixel around `p` that lies inside the box.
fn box_coverage(p: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>) -> f32 {
    let span = clamp(min(p + 0.5, hi) - max(p - 0.5, lo), vec2<f32>(0.0), vec2<f32>(1.0));
    return span.x * span.y;
}

fn rounded_coverage(p: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, radius: f32) -> f32 {
    let edge = box_coverage(p, lo, hi);
    let half_size = (hi - lo) * 0.5;
    let r = min(radius, min(half_size.x, half_size.y));
    if r < 0.5 || edge == 0.0 {
        return edge;
    }
    // Straight edges stay exact; only the corners use the distance field.
    let q = abs(p - (lo + hi) * 0.5) - half_size + r;
    if q.x <= 0.0 || q.y <= 0.0 {
        return edge;
    }
    return min(edge, clamp(0.5 - (length(q) - r), 0.0, 1.0));
}

fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

fn erf2(v: vec2<f32>) -> vec2<f32> {
    let s = sign(v);
    let a = abs(v);
    var r = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    r = r * r;
    return s - s / (r * r);
}

fn blur_along_x(x: f32, y: f32, sigma: f32, corner: f32, half_size: vec2<f32>) -> f32 {
    let delta = min(half_size.y - corner - abs(y), 0.0);
    let curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf2((x + vec2<f32>(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

// Gaussian blur of a rounded box: exact across, four samples along.
fn shadow_coverage(pixel: vec2<f32>, lo: vec2<f32>, hi: vec2<f32>, radius: f32, sigma: f32) -> f32 {
    if sigma < 0.1 {
        return rounded_coverage(pixel, lo, hi, radius);
    }
    let half_size = (hi - lo) * 0.5;
    let p = pixel - (lo + hi) * 0.5;
    let corner = min(radius, min(half_size.x, half_size.y));
    let low = p.y - half_size.y;
    let high = p.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    var y = start + step * 0.5;
    var alpha = 0.0;
    for (var i = 0; i < 4; i++) {
        alpha += blur_along_x(p.x, p.y - y, sigma, corner, half_size) * gaussian(y, sigma) * step;
        y += step;
    }
    return clamp(alpha, 0.0, 1.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let p = in.pixel;
    var color = vec4<f32>(0.0);
    switch in.kind {
        case 0u: {
            let lo = in.shape.xy;
            let hi = in.shape.zw;
            let radius = in.params.x;
            let border = in.params.y;
            let outer = rounded_coverage(p, lo, hi, radius);
            if border > 0.0 {
                let inner = rounded_coverage(p, lo + border, hi - border, max(radius - border, 0.0));
                color = in.color * inner + in.border_color * max(outer - inner, 0.0);
            } else {
                color = in.color * outer;
            }
        }
        case 1u: {
            color = in.color * shadow_coverage(p, in.shape.xy, in.shape.zw, in.params.x, in.params.y);
        }
        case 2u: {
            let width = in.params.x;
            let len = in.shape.x;
            let along = clamp(min(in.local.x + 0.5, len) - max(in.local.x - 0.5, 0.0), 0.0, 1.0);
            let w = max(width, 1.0) * 0.5;
            let across = clamp(min(in.local.y + 0.5, w) - max(in.local.y - 0.5, -w), 0.0, 1.0);
            color = in.color * (along * across * min(width, 1.0));
        }
        case 3u: {
            let size = vec2<f32>(textureDimensions(mask_atlas));
            let a = textureSampleLevel(mask_atlas, atlas_sampler, in.local / size, 0.0).r;
            // Blending in sRGB space makes dark text heavier and light text thinner than
            // linear blending would. Lift the coverage of light text to even this out.
            let luma = dot(in.color.rgb / max(in.color.a, 1e-4), vec3<f32>(0.30, 0.59, 0.11));
            let k = 0.6 * clamp(luma * 2.0 - 0.8, 0.0, 1.0);
            color = in.color * (a * (k + 1.0) / (a * k + 1.0));
        }
        case 4u: {
            let size = vec2<f32>(textureDimensions(color_atlas));
            color = textureSampleLevel(color_atlas, atlas_sampler, in.local / size, 0.0) * in.color.a;
        }
        default: {}
    }
    color *= box_coverage(p, in.clip.xy, in.clip.zw);
    if globals.linear_out == 1u && color.a > 0.0 {
        color = vec4<f32>(to_linear(color.rgb / color.a) * color.a, color.a);
    }
    return color;
}
