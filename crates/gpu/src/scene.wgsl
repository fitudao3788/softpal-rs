// Paints the layers of a picture. The arithmetic follows softpal_core::render, which is the reference.
struct Screen { size: vec2f, srgb: f32, sharp: f32, input: vec2f, origin: vec2f, output: vec2f, pad: vec2f }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var tex: texture_2d<f32>;
@group(0) @binding(2) var tex2: texture_2d<f32>;

struct In {
    @location(0) area: vec4f,
    @location(1) rect: vec4f,
    @location(2) a: vec4f,
    @location(3) b: vec4f,
    @location(4) color: vec4f,
    @location(5) c: vec4f,
}
struct V {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) rect: vec4f,
    @location(1) @interpolate(flat) a: vec4f,
    @location(2) @interpolate(flat) b: vec4f,
    @location(3) @interpolate(flat) color: vec4f,
    @location(4) @interpolate(flat) c: vec4f,
}
@vertex fn corner(@builtin(vertex_index) i: u32, v: In) -> V {
    let p = mix(v.area.xy, v.area.zw, vec2f(f32(i & 1u), f32(i >> 1u))) / screen.size;
    return V(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), v.rect, v.a, v.b, v.color, v.c);
}

// Pictures are stored as blue, green, red, opacity.
fn bytes(t: vec4f) -> vec4f { return round(t.bgra * 255.0); }

// b.z: how the colour meets the picture below: 0 normal, 2 add, 3 subtract, 4 multiply.
fn shade(s: vec4f, tint: vec4f, mode: f32) -> vec4f {
    let c = floor((s * tint + 127.0) / 255.0 + 0.0001);
    if c.a == 0.0 { discard; }
    if mode == 2.0 || mode == 3.0 { return vec4f(floor(c.rgb * c.a / 255.0 + 0.0001) / 255.0, 0.0); }
    let a = c.a / 255.0;
    if mode == 4.0 { return vec4f(1.0 - a + c.rgb / 255.0 * a, 1.0); }
    return vec4f(c.rgb / 255.0, a);
}

// a: position; b.w: the opacity of the picture does not matter.
@fragment fn straight(v: V) -> @location(0) vec4f {
    let p = vec2i(floor(v.at.xy)) - vec2i(v.a.xy) + vec2i(v.rect.xy);
    var s = bytes(textureLoad(tex, p, 0));
    if v.b.w != 0.0 { s.a = 255.0; }
    return shade(s, v.color, v.b.z);
}

fn wave(i: f32, n: f32, phase: f32, amount: f32) -> f32 {
    let u = clamp(amount, 0.0, 0.99);
    let d = (i + 0.5) / n * 180.0 + 360.0 * (1.0 - u) * phase;
    return sin(d * 3.14159265 / (180.0 * (1.0 - u))) * 0.1 * u;
}
fn texel(p: vec2i, rect: vec4f) -> vec4f {
    let size = vec2i(rect.zw - rect.xy);
    if any(p < vec2i(0)) || any(p >= size) { return vec4f(0.0); }
    let s = bytes(textureLoad(tex, p + vec2i(rect.xy), 0));
    return vec4f(s.rgb * s.a, s.a);
}
// a: centre, 1/scale; b: cosine and sine; c: phase and strength of a ripple, whether there is one.
@fragment fn turned(v: V) -> @location(0) vec4f {
    let size = v.rect.zw - v.rect.xy;
    let d = (floor(v.at.xy) + 0.5 - v.a.xy) * v.a.z;
    var p = vec2f(d.x * v.b.x + d.y * v.b.y, d.y * v.b.x - d.x * v.b.y) + size / 2.0 - 0.5;
    if v.c.w != 0.0 && all(p > vec2f(-1.0)) && all(p < size) {
        let i = min(floor(max(p, vec2f(0.0))), size - 1.0);
        p = clamp(p + vec2f(wave(i.y, size.y, v.c.x, v.c.y), wave(i.x, size.x, v.c.x, v.c.z)) * size, vec2f(0.0), size - 1.0);
    }
    let f = floor(p);
    if any(f < vec2f(-1.0)) || any(f >= size) { discard; }
    let t = p - f;
    let q = vec2i(f);
    let s = mix(mix(texel(q, v.rect), texel(q + vec2i(1, 0), v.rect), t.x), mix(texel(q + vec2i(0, 1), v.rect), texel(q + vec2i(1, 1), v.rect), t.x), t.y);
    if s.a < 0.5 { discard; }
    return shade(vec4f(floor(s.rgb / s.a + 0.5), floor(s.a + 0.5)), v.color, v.b.z);
}

// rect: place of the glyph; a: position; c: x, y, line width and position of the soft edge; b: line height, whether there is an edge.
@fragment fn glyph(v: V) -> @location(0) vec4f {
    let at = vec2i(floor(v.at.xy));
    var a = i32(round(textureLoad(tex, at - vec2i(v.a.xy) + vec2i(v.rect.xy), 0).r * 255.0));
    if v.b.y != 0.0 {
        let c = vec4i(v.c);
        let t = max(at.y - c.y, 0) / max(i32(v.b.x), 1) * c.z + at.x - c.x;
        let full = max(c.w - 64, 0);
        if full <= t { a = select(0, (a * clamp(full - t + 64, 0, 64)) >> 6u, c.w > t); }
    }
    return shade(vec4f(v.color.rgb, f32(a)), vec4f(255.0, 255.0, 255.0, v.color.a), 0.0);
}

// One colour with an opacity of 0..1.
@fragment fn plain(v: V) -> @location(0) vec4f { return vec4f(v.color.rgb / 255.0, v.color.a); }

// a: phase and strength.
@fragment fn ripple(v: V) -> @location(0) vec4f {
    let at = floor(v.at.xy);
    let d = floor(vec2f(wave(at.y, screen.size.y, v.a.x, v.a.y), wave(at.x, screen.size.x, v.a.x, v.a.z)) * screen.size + 0.5);
    return vec4f(textureLoad(tex, vec2i(clamp(at + d, vec2f(0.0), screen.size - 1.0)), 0).rgb, 1.0);
}

// a.x: size of the blocks.
@fragment fn mosaic(v: V) -> @location(0) vec4f {
    let n = i32(v.a.x);
    let size = vec2i(screen.size);
    let small = max(size / n, vec2i(1));
    let p = min((vec2i(floor(v.at.xy)) * max(128 * small / size, vec2i(1))) >> vec2u(7u), small - 1) * n;
    return vec4f(textureLoad(tex, p, 0).bgr, 1.0);
}

// a.x: threshold; tex2: the mask.
@fragment fn rule(v: V) -> @location(0) vec4f {
    let at = vec2i(floor(v.at.xy));
    let m = i32(round(textureLoad(tex2, at * vec2i(textureDimensions(tex2)) / vec2i(screen.size), 0).r * 255.0));
    let th = i32(v.a.x);
    var a = 255;
    if m >= th { a = clamp(min(th + 31, 255) - m, 0, 31) * 8; }
    return vec4f(textureLoad(tex, at, 0).bgr, f32(a) / 255.0);
}
