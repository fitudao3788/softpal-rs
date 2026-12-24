// Brings the finished picture to the size of the window.
//
// `easu` and `rcas` are ports of AMD FidelityFX Super Resolution 1.0.
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
// rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
// persons to whom the Software is furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
// Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
// WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
// COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
// OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
struct Screen { size: vec2f, srgb: f32, sharp: f32, input: vec2f, origin: vec2f, output: vec2f, pad: vec2f }
@group(0) @binding(0) var<uniform> screen: Screen;
@group(0) @binding(1) var tex: texture_2d<f32>;

@vertex fn whole(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = (screen.origin + screen.output * vec2f(f32(i & 1u), f32(i >> 1u))) / screen.size;
    return vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}
fn load(p: vec2i) -> vec3f { return textureLoad(tex, clamp(p, vec2i(0), vec2i(textureDimensions(tex)) - 1), 0).rgb; }
// Some windows expect linear light.
fn out(c: vec3f) -> vec4f {
    if screen.srgb == 0.0 { return vec4f(c, 1.0); }
    return vec4f(select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045)), 1.0);
}

@fragment fn bilinear(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = clamp((at.xy - screen.origin) * screen.input / screen.output - 0.5, vec2f(0.0), screen.input - 1.0);
    let q = vec2i(floor(p));
    let t = fract(p);
    return out(mix(mix(load(q), load(q + vec2i(1, 0)), t.x), mix(load(q + vec2i(0, 1)), load(q + vec2i(1, 1)), t.x), t.y));
}

fn luma(c: vec3f) -> f32 { return c.b * 0.5 + c.r * 0.5 + c.g; }
struct Edge { dir: vec2f, len: f32 }
fn edge(e: Edge, w: f32, a: f32, b: f32, c: f32, d: f32, f: f32) -> Edge {
    let x = d - b;
    let y = f - a;
    let lx = saturate(abs(x) / max(max(abs(d - c), abs(c - b)), 1e-6));
    let ly = saturate(abs(y) / max(max(abs(f - c), abs(c - a)), 1e-6));
    return Edge(e.dir + vec2f(x, y) * w, e.len + (lx * lx + ly * ly) * w);
}
fn tap(sum: vec4f, off: vec2f, dir: vec2f, len: vec2f, lob: f32, clp: f32, c: vec3f) -> vec4f {
    let v = vec2f(dot(off, dir), dot(off, vec2f(-dir.y, dir.x))) * len;
    let d = min(dot(v, v), clp);
    let b = 0.4 * d - 1.0;
    let a = lob * d - 1.0;
    let w = (1.5625 * b * b - 0.5625) * a * a;
    return sum + vec4f(c * w, w);
}
@fragment fn easu(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let pos = (at.xy - screen.origin) * screen.input / screen.output - 0.5;
    let fp = floor(pos);
    let p = pos - fp;
    let o = vec2i(fp);
    //    b c
    //  e f g h
    //  i j k l
    //    n o
    let b = load(o + vec2i(0, -1)); let c = load(o + vec2i(1, -1));
    let e = load(o + vec2i(-1, 0)); let f = load(o); let g = load(o + vec2i(1, 0)); let h = load(o + vec2i(2, 0));
    let i = load(o + vec2i(-1, 1)); let j = load(o + vec2i(0, 1)); let k = load(o + vec2i(1, 1)); let l = load(o + vec2i(2, 1));
    let n = load(o + vec2i(0, 2)); let q = load(o + vec2i(1, 2));
    let bl = luma(b); let cl = luma(c); let el = luma(e); let fl = luma(f); let gl = luma(g); let hl = luma(h);
    let il = luma(i); let jl = luma(j); let kl = luma(k); let ll = luma(l); let nl = luma(n); let ql = luma(q);
    var s = Edge(vec2f(0.0), 0.0);
    s = edge(s, (1.0 - p.x) * (1.0 - p.y), bl, el, fl, gl, jl);
    s = edge(s, p.x * (1.0 - p.y), cl, fl, gl, hl, kl);
    s = edge(s, (1.0 - p.x) * p.y, fl, il, jl, kl, nl);
    s = edge(s, p.x * p.y, gl, jl, kl, ll, ql);
    let r = dot(s.dir, s.dir);
    let dir = select(s.dir * inverseSqrt(max(r, 1e-12)), vec2f(1.0, 0.0), r < 1.0 / 32768.0);
    let half = s.len * 0.5;
    let len = half * half;
    let stretch = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
    let len2 = vec2f(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    let lob = 0.5 + (0.21 - 0.5) * len;
    let clp = 1.0 / lob;
    var t = vec4f(0.0);
    t = tap(t, vec2f(0.0, -1.0) - p, dir, len2, lob, clp, b);
    t = tap(t, vec2f(1.0, -1.0) - p, dir, len2, lob, clp, c);
    t = tap(t, vec2f(-1.0, 1.0) - p, dir, len2, lob, clp, i);
    t = tap(t, vec2f(0.0, 1.0) - p, dir, len2, lob, clp, j);
    t = tap(t, vec2f(0.0, 0.0) - p, dir, len2, lob, clp, f);
    t = tap(t, vec2f(-1.0, 0.0) - p, dir, len2, lob, clp, e);
    t = tap(t, vec2f(1.0, 1.0) - p, dir, len2, lob, clp, k);
    t = tap(t, vec2f(2.0, 1.0) - p, dir, len2, lob, clp, l);
    t = tap(t, vec2f(2.0, 0.0) - p, dir, len2, lob, clp, h);
    t = tap(t, vec2f(1.0, 0.0) - p, dir, len2, lob, clp, g);
    t = tap(t, vec2f(1.0, 2.0) - p, dir, len2, lob, clp, q);
    t = tap(t, vec2f(0.0, 2.0) - p, dir, len2, lob, clp, n);
    return vec4f(clamp(t.rgb / t.a, min(min(f, g), min(j, k)), max(max(f, g), max(j, k))), 1.0);
}

@fragment fn rcas(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = vec2i(floor(at.xy - screen.origin));
    let b = load(p + vec2i(0, -1)); let d = load(p + vec2i(-1, 0)); let e = load(p); let f = load(p + vec2i(1, 0)); let h = load(p + vec2i(0, 1));
    let lo = min(min(b, d), min(f, h));
    let hi = max(max(b, d), max(f, h));
    let hit_lo = min(lo, e) / max(4.0 * hi, vec3f(1e-5));
    let hit_hi = (1.0 - max(hi, e)) / min(4.0 * lo - 4.0, vec3f(-1e-5));
    let l = max(-hit_lo, hit_hi);
    let lobe = max(-0.1875, min(max(l.r, max(l.g, l.b)), 0.0)) * screen.sharp;
    return out(saturate((lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0)));
}

// The user interface, pixel by pixel.
@fragment fn overlay(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let c = textureLoad(tex, vec2i(floor(at.xy) - screen.origin), 0);
    if c.a == 0.0 { discard; }
    return vec4f(out(min(c.rgb / c.a, vec3f(1.0))).rgb * c.a, c.a);
}
