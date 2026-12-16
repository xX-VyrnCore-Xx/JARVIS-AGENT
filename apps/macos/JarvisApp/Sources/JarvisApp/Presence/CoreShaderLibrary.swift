import Metal

/// Metal Shading Language source for the holographic core. It is compiled at launch with
/// `makeLibrary(source:)` because SwiftPM cannot build `.metallib` resources outside Xcode.
///
/// Two passes, both additive on a transparent layer:
///  1. `field_fragment`: ray-traced procedural scene (wire shell, tilted segmented rings, core glow,
///     energy filaments, HUD arcs). Nothing is sampled from an image.
///  2. `particle_*`: instanced point sprites on 3D orbits computed entirely in the vertex shader.
enum CoreShaderLibrary {
    static func makeLibrary(device: MTLDevice) throws -> MTLLibrary {
        try device.makeLibrary(source: source, options: nil)
    }

    static let source = #"""
        #include <metal_stdlib>
        using namespace metal;

        struct Uniforms {
            float4 a;   // time, width, height, brightness
            float4 b;   // rotX, rotY, rotZ, pulse (0.. ~1.4)
            float4 c;   // flow, warm, alert, amber
            float4 d;   // audio level, point scale, ringBoost, seconds since the state last changed
        };

        struct VOut { float4 pos [[position]]; float2 uv; };

        vertex VOut field_vertex(uint vid [[vertex_id]]) {
            float2 p = float2(float((vid << 1) & 2), float(vid & 2));
            VOut o;
            o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0);
            o.uv = p * 2.0 - 1.0;
            return o;
        }

        constant float kFov = 0.38;
        constant float kCam = 4.0;
        constant float kR = 0.8;

        float3x3 rotX(float a) { float c = cos(a), s = sin(a); return float3x3(float3(1,0,0), float3(0,c,s), float3(0,-s,c)); }
        float3x3 rotY(float a) { float c = cos(a), s = sin(a); return float3x3(float3(c,0,-s), float3(0,1,0), float3(s,0,c)); }
        float3x3 rotZ(float a) { float c = cos(a), s = sin(a); return float3x3(float3(c,s,0), float3(-s,c,0), float3(0,0,1)); }

        // Sine-free hashes: `fract(sin(x) * 43758)` loses precision for large arguments and shows up as rectangular seams in the noise.
        float hash11(float n) { float x = fract(n * 0.1031); x *= x + 33.33; x *= x + x; return fract(x); }
        float hash21(float2 p) {
            float3 p3 = fract(float3(p.xyx) * 0.1031);
            p3 += dot(p3, p3.yzx + 33.33);
            return fract((p3.x + p3.y) * p3.z);
        }

        float vnoise(float2 p) {
            float2 i = floor(p), f = fract(p);
            f = f * f * (3.0 - 2.0 * f);
            float a = hash21(i), b = hash21(i + float2(1,0)), c = hash21(i + float2(0,1)), d = hash21(i + float2(1,1));
            return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
        }

        float fbm(float2 p) {
            float v = 0.0, a = 0.5;
            for (int i = 0; i < 4; i++) { v += a * vnoise(p); p = p * 2.03 + 11.7; a *= 0.5; }
            return v;
        }

        float3 palette(float warm, float amber, float alert) {
            float3 gold = float3(1.0, 0.82, 0.40);
            float3 orange = float3(1.0, 0.50, 0.02);
            float3 amberC = float3(1.0, 0.69, 0.13);
            float3 red = float3(1.0, 0.24, 0.20);
            float3 c = mix(gold, orange, warm);
            c = mix(c, amberC, amber);
            return mix(c, red, alert);
        }

        // Thin glowing line of half-width w at signed distance d.
        float lineGlow(float d, float w) { return exp(-(d * d) / (w * w)); }

        // Segmented ring lying in a plane with normal n, radius R (ray: ro + t rd).
        float ringField(float3 ro, float3 rd, float3 n, float R, float w, float dashes, float phase, float duty) {
            float denom = dot(rd, n);
            if (abs(denom) < 1e-4) return 0.0;
            float t = -dot(ro, n) / denom;
            if (t < 0.0) return 0.0;
            float3 p = ro + rd * t;
            float d = abs(length(p) - R);
            float3 helper = abs(n.y) < 0.9 ? float3(0, 1, 0) : float3(1, 0, 0);
            float3 u = normalize(cross(n, helper));
            float3 v = cross(n, u);
            float ang = atan2(dot(p, v), dot(p, u));
            float seg = smoothstep(duty - 0.12, duty + 0.12, sin(ang * dashes + phase) * 0.5 + 0.5);
            return lineGlow(d, w) * mix(0.25, 1.0, seg);
        }

        // Wire shell with procedural circuit cells; q is the object-space unit normal.
        float shellPattern(float3 q, float t) {
            float lon = atan2(q.z, q.x);
            float lat = asin(clamp(q.y, -1.0, 1.0));
            float2 g = float2(lon * 24.0 / 6.2831853, lat * 12.0 / 3.14159265 + 6.0);
            float2 f = fract(g);
            float2 cell = floor(g);
            float mer = exp(-pow(min(f.x, 1.0 - f.x) / 0.045, 2.0));
            float par = exp(-pow(min(f.y, 1.0 - f.y) / 0.045, 2.0));
            float h = hash21(cell);
            // Short circuit segments inside some cells.
            float seg = 0.0;
            if (h > 0.55) {
                float2 c = f - 0.5;
                float diag = (h > 0.78) ? abs(c.x - c.y) : abs(c.x);
                seg = exp(-pow(diag / 0.05, 2.0)) * smoothstep(0.5, 0.2, abs(c.y)) * 0.9;
            }
            float live = 0.55 + 0.45 * sin(t * (0.6 + h * 1.4) + h * 40.0);
            float nodes = exp(-pow(length(f - 0.5) / 0.09, 2.0)) * step(0.7, h) * (0.6 + 0.4 * live);
            return (mer * 0.55 + par * 0.55) * (0.5 + 0.5 * live) + seg * live + nodes * 1.4;
        }

        fragment float4 field_fragment(VOut in [[stage_in]], constant Uniforms& U [[buffer(0)]]) {
            float t = U.a.x;
            float aspect = U.a.y / max(U.a.z, 1.0);
            float2 uv = in.uv;
            uv.x *= aspect;
            float bright = U.a.w;
            float pulse = U.b.w;
            float flow = U.c.x;
            float level = U.d.x;
            float3 tint = palette(U.c.y, U.c.w, U.c.z);
            float3 white = float3(1.0, 0.96, 0.85);

            float3 ro = float3(0, 0, kCam);
            float3 rd = normalize(float3(uv * kFov, -1.0));
            float3x3 M = rotZ(U.b.z) * rotY(U.b.y) * rotX(U.b.x);
            float3x3 Mi = transpose(M);

            float3 acc = float3(0.0);
            float r2 = dot(uv, uv);
            float r = sqrt(r2);

            // --- Core glow: pulsing hot centre plus a soft halo (controlled bloom).
            float core = exp(-r2 * 38.0) * (1.2 + 0.8 * pulse + 0.8 * level);
            float halo = exp(-r2 * 5.0) * (0.34 + 0.18 * pulse + 0.2 * level);
            acc += mix(tint, white, 0.65) * core + tint * halo;

            // --- Wire shell (front and back faces; back dimmer so the sphere reads as a hologram).
            float b = dot(ro, rd);
            float cdisc = dot(ro, ro) - kR * kR;
            float h = b * b - cdisc;
            if (h > 0.0) {
                float sq = sqrt(h);
                float t0 = -b - sq, t1 = -b + sq;
                float3 pn = ro + rd * t0, pf = ro + rd * t1;
                float3 qn = normalize(Mi * pn), qf = normalize(Mi * pf);
                float fres = pow(1.0 - clamp(dot(normalize(pn), -rd), 0.0, 1.0), 2.5);
                float front = shellPattern(qn, t) * (0.55 + fres);
                float back = shellPattern(qf, t + 3.0) * 0.38;
                acc += tint * (front + back) * 0.9;
                acc += tint * fres * 0.55;
            }

            // --- Independent tilted rings (own axes, own speeds), segmented like a HUD.
            for (int k = 0; k < 9; k++) {
                float fk = float(k);
                float dirn = (k % 2 == 0) ? 1.0 : -1.0;
                float spin = t * (0.12 + 0.05 * fk) * dirn * (0.5 + 0.5 * flow);
                float3x3 Rk = rotZ(0.35 * fk + spin * 0.4) * rotX(0.5 + 0.31 * fk + spin) * rotY(0.7 * fk - spin * 0.6);
                float3 n = normalize(M * (Rk * float3(0, 1, 0)));
                float radius = (0.86 + 0.052 * fk) * (1.0 + 0.025 * level + 0.012 * pulse);
                float w = 0.006 + 0.004 * fract(fk * 0.37);
                float rf = ringField(ro, rd, n, radius, w, 10.0 + 5.0 * fk, t * (0.6 + 0.25 * fk) * dirn * flow, 0.42 + 0.05 * sin(fk));
                acc += tint * rf * (0.5 + 0.03 * fk) * U.d.z;
            }

            // --- Energy filaments: ridged noise streaks flowing outwards from the centre.
            float ang = atan2(uv.y, uv.x);
            // Sampled on a radial coordinate (direction x distance), not on the angle itself: atan2 jumps at ±pi and left a seam.
            float2 dir = uv / max(r, 1e-4);
            float rad = max(r * 3.2 - t * 0.35 * flow, -2.0) + 3.0;
            float n1 = fbm(dir * rad * 1.9 + float2(0.0, t * 0.05));
            float ridge = pow(1.0 - abs(n1 * 2.0 - 1.0), 9.0);
            float radial = smoothstep(0.12, 0.3, r) * smoothstep(0.98, 0.5, r);
            acc += mix(tint, white, 0.25) * ridge * radial * (0.55 + 0.5 * flow);

            // --- Radial arcs bursting from the core.
            float rays = pow(abs(sin(ang * 9.0 + t * 0.25 * flow + n1 * 3.0)), 30.0);
            acc += tint * rays * exp(-r * 3.4) * (0.5 + 0.5 * pulse + 0.6 * level);

            // --- Voice ripples: rings leave the core while sound is really playing; their strength is the measured level.
            float lv = smoothstep(0.02, 0.2, level);
            for (int k = 0; k < 3; k++) {
                float ph = fract(t * 0.8 + float(k) / 3.0);
                float rr = 0.16 + ph * 0.72;
                acc += mix(tint, white, 0.35) * lineGlow(r - rr, 0.008 + 0.022 * ph) * (1.0 - ph) * (1.0 - ph) * lv * (0.5 + level) * 1.3;
            }

            // --- State change: one shock wave travels out from the core and fades, so a change is felt rather than jumped to.
            float age = U.d.w;
            if (age < 2.6) {
                float front = age * 0.85;
                float wave = lineGlow(r - front, 0.012 + 0.03 * age) * exp(-age * 1.7);
                acc += mix(tint, white, 0.5) * wave * 1.1;
                acc += tint * exp(-r2 * 9.0) * exp(-age * 3.0) * 0.6;
            }

            // --- Outer HUD arcs (screen-space, partial, counter-rotating).
            for (int k = 0; k < 4; k++) {
                float fk = float(k);
                float rr = 0.88 + 0.045 * fk;
                float dirn = (k % 2 == 0) ? 1.0 : -1.0;
                float a0 = ang - t * (0.10 + 0.04 * fk) * dirn * (0.4 + 0.6 * flow) - fk * 1.7;
                float gate = smoothstep(0.0, 0.25, sin(a0 * (1.0 + float(k % 2)) + 0.8)) * smoothstep(1.0, 0.55, abs(sin(a0 * 0.5)));
                acc += mix(tint, float3(0.0, 0.78, 1.0), 0.18 + 0.1 * fk) * lineGlow(r - rr, 0.004 + 0.002 * fk) * gate * 0.75;
            }

            acc *= bright;
            // Soft tone map keeps bright cores from clipping into flat white.
            float3 mapped = 1.0 - exp(-acc * 1.15);
            float a = clamp(max(max(mapped.r, mapped.g), mapped.b), 0.0, 1.0);
            return float4(mapped, a);
        }

        // ---------------------------------------------------------------- particles

        struct PVOut { float4 pos [[position]]; float size [[point_size]]; float4 color; };

        vertex PVOut particle_vertex(uint vid [[vertex_id]], constant Uniforms& U [[buffer(0)]], constant float4* seeds [[buffer(1)]]) {
            float4 s = seeds[vid];           // x radius, y inclination, z phase, w speed
            float t = U.a.x;
            float flow = U.c.x;
            float aspect = U.a.y / max(U.a.z, 1.0);
            float theta = s.z + t * s.w * (0.35 + 0.9 * flow);
            float rad = s.x * (1.0 + 0.04 * sin(t * 0.7 + s.z * 3.0)) * (1.0 + 0.03 * U.d.x);
            float3 p = float3(cos(theta) * rad, 0.0, sin(theta) * rad);
            float node = fract(s.y * 7.13) * 6.2831853;
            p = rotY(node) * (rotX((s.y - 0.5) * 3.0) * p);
            float3x3 M = rotZ(U.b.z) * rotY(U.b.y) * rotX(U.b.x);
            p = M * p;
            float depth = kCam - p.z;
            float2 uv = p.xy / depth / kFov;
            PVOut o;
            o.pos = float4(uv.x / aspect, uv.y, 0.0, 1.0);
            float near = clamp(1.0 - (depth - 2.8) / 2.4, 0.15, 1.0);
            o.size = (1.4 + 2.6 * fract(s.z * 13.1)) * U.d.y * (0.6 + 0.8 * near);
            float3 tint = palette(U.c.y, U.c.w, U.c.z);
            float3 hot = mix(tint, float3(1.0, 0.95, 0.8), fract(s.z * 5.7) * 0.5);
            float twinkle = 0.65 + 0.35 * sin(t * (1.5 + s.w * 3.0) + s.z * 20.0);
            o.color = float4(hot * near * twinkle * U.a.w, near * twinkle);
            return o;
        }

        fragment float4 particle_fragment(PVOut in [[stage_in]], float2 pc [[point_coord]]) {
            float d = length(pc * 2.0 - 1.0);
            float a = smoothstep(1.0, 0.0, d);
            a *= a;
            float3 c = in.color.rgb * a;
            return float4(c, clamp(max(max(c.r, c.g), c.b), 0.0, 1.0));
        }
        """#
}
