namespace Jarvis.Presence.D3D12;

/// <summary>HLSL source of the holographic core: a port of the macOS Metal shaders (same scene, same uniform layout). Compiled at start by the D3D compiler; nothing is sampled from an image.
/// Pass 1 <c>FieldPS</c>: ray-traced procedural scene (wire shell, tilted segmented rings, core glow, filaments, voice ripples, state-change wave, HUD arcs).
/// Pass 2 <c>ParticleVS/PS</c>: instanced quads on 3D orbits computed from the seeds and the clock. Both are additive.</summary>
internal static class CoreShaders
{
    public const string Source = """
        cbuffer U : register(b0)
        {
            float4 ua; // time, width, height, brightness
            float4 ub; // rotX, rotY, rotZ, pulse
            float4 uc; // flow, warm, alert, amber
            float4 ud; // audio level, point scale, ringBoost, seconds since the state changed
        };

        StructuredBuffer<float4> seeds : register(t0);

        static const float kFov = 0.38;
        static const float kCam = 4.0;
        static const float kR = 0.8;

        // 3x3 matrices stored as columns so the maths is identical to the Metal version.
        struct M3 { float3 c0; float3 c1; float3 c2; };
        float3 mulv(M3 m, float3 v) { return m.c0 * v.x + m.c1 * v.y + m.c2 * v.z; }
        M3 mulm(M3 a, M3 b) { M3 r; r.c0 = mulv(a, b.c0); r.c1 = mulv(a, b.c1); r.c2 = mulv(a, b.c2); return r; }
        M3 tr(M3 m) { M3 r; r.c0 = float3(m.c0.x, m.c1.x, m.c2.x); r.c1 = float3(m.c0.y, m.c1.y, m.c2.y); r.c2 = float3(m.c0.z, m.c1.z, m.c2.z); return r; }
        M3 rotX(float a) { float c = cos(a), s = sin(a); M3 m; m.c0 = float3(1,0,0); m.c1 = float3(0,c,s); m.c2 = float3(0,-s,c); return m; }
        M3 rotY(float a) { float c = cos(a), s = sin(a); M3 m; m.c0 = float3(c,0,-s); m.c1 = float3(0,1,0); m.c2 = float3(s,0,c); return m; }
        M3 rotZ(float a) { float c = cos(a), s = sin(a); M3 m; m.c0 = float3(c,s,0); m.c1 = float3(-s,c,0); m.c2 = float3(0,0,1); return m; }

        float hash21(float2 p)
        {
            float3 p3 = frac(float3(p.xyx) * 0.1031);
            p3 += dot(p3, p3.yzx + 33.33);
            return frac((p3.x + p3.y) * p3.z);
        }

        float vnoise(float2 p)
        {
            float2 i = floor(p), f = frac(p);
            f = f * f * (3.0 - 2.0 * f);
            float a = hash21(i), b = hash21(i + float2(1,0)), c = hash21(i + float2(0,1)), d = hash21(i + float2(1,1));
            return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
        }

        float fbm(float2 p)
        {
            float v = 0.0, a = 0.5;
            [unroll] for (int i = 0; i < 4; i++) { v += a * vnoise(p); p = p * 2.03 + 11.7; a *= 0.5; }
            return v;
        }

        float3 palette(float warm, float amber, float alert)
        {
            float3 gold = float3(1.0, 0.82, 0.40);
            float3 orange = float3(1.0, 0.50, 0.02);
            float3 amberC = float3(1.0, 0.69, 0.13);
            float3 red = float3(1.0, 0.24, 0.20);
            float3 c = lerp(gold, orange, warm);
            c = lerp(c, amberC, amber);
            return lerp(c, red, alert);
        }

        float lineGlow(float d, float w) { return exp(-(d * d) / (w * w)); }

        float ringField(float3 ro, float3 rd, float3 n, float R, float w, float dashes, float phase, float duty)
        {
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
            return lineGlow(d, w) * lerp(0.25, 1.0, seg);
        }

        float shellPattern(float3 q, float t)
        {
            float lon = atan2(q.z, q.x);
            float lat = asin(clamp(q.y, -1.0, 1.0));
            float2 g = float2(lon * 24.0 / 6.2831853, lat * 12.0 / 3.14159265 + 6.0);
            float2 f = frac(g);
            float2 cell = floor(g);
            float mer = exp(-pow(min(f.x, 1.0 - f.x) / 0.045, 2.0));
            float par = exp(-pow(min(f.y, 1.0 - f.y) / 0.045, 2.0));
            float h = hash21(cell);
            float seg = 0.0;
            if (h > 0.55)
            {
                float2 c = f - 0.5;
                float diag = (h > 0.78) ? abs(c.x - c.y) : abs(c.x);
                seg = exp(-pow(diag / 0.05, 2.0)) * smoothstep(0.5, 0.2, abs(c.y)) * 0.9;
            }
            float live = 0.55 + 0.45 * sin(t * (0.6 + h * 1.4) + h * 40.0);
            float nodes = exp(-pow(length(f - 0.5) / 0.09, 2.0)) * step(0.7, h) * (0.6 + 0.4 * live);
            return (mer * 0.55 + par * 0.55) * (0.5 + 0.5 * live) + seg * live + nodes * 1.4;
        }

        struct VOut { float4 pos : SV_Position; float2 uv : TEXCOORD0; };

        VOut FieldVS(uint vid : SV_VertexID)
        {
            float2 p = float2((vid << 1) & 2, vid & 2);
            VOut o;
            o.pos = float4(p * 2.0 - 1.0, 0.0, 1.0);
            o.uv = p * 2.0 - 1.0;
            return o;
        }

        float4 FieldPS(VOut i) : SV_Target
        {
            float t = ua.x;
            float aspect = ua.y / max(ua.z, 1.0);
            float2 uv = i.uv;
            uv.x *= aspect;
            float bright = ua.w;
            float pulse = ub.w;
            float flow = uc.x;
            float level = ud.x;
            float3 tint = palette(uc.y, uc.w, uc.z);
            float3 white = float3(1.0, 0.96, 0.85);

            float3 ro = float3(0, 0, kCam);
            float3 rd = normalize(float3(uv * kFov, -1.0));
            M3 M = mulm(rotZ(ub.z), mulm(rotY(ub.y), rotX(ub.x)));
            M3 Mi = tr(M);

            float3 acc = float3(0.0, 0.0, 0.0);
            float r2 = dot(uv, uv);
            float r = sqrt(r2);

            float core = exp(-r2 * 38.0) * (1.2 + 0.8 * pulse + 0.8 * level);
            float halo = exp(-r2 * 5.0) * (0.34 + 0.18 * pulse + 0.2 * level);
            acc += lerp(tint, white, 0.65) * core + tint * halo;

            float b = dot(ro, rd);
            float cdisc = dot(ro, ro) - kR * kR;
            float h = b * b - cdisc;
            if (h > 0.0)
            {
                float sq = sqrt(h);
                float t0 = -b - sq, t1 = -b + sq;
                float3 pn = ro + rd * t0, pf = ro + rd * t1;
                float3 qn = normalize(mulv(Mi, pn)), qf = normalize(mulv(Mi, pf));
                float fres = pow(1.0 - clamp(dot(normalize(pn), -rd), 0.0, 1.0), 2.5);
                float front = shellPattern(qn, t) * (0.55 + fres);
                float back = shellPattern(qf, t + 3.0) * 0.38;
                acc += tint * (front + back) * 0.9;
                acc += tint * fres * 0.55;
            }

            [loop] for (int k = 0; k < 9; k++)
            {
                float fk = float(k);
                float dirn = (k % 2 == 0) ? 1.0 : -1.0;
                float spin = t * (0.12 + 0.05 * fk) * dirn * (0.5 + 0.5 * flow);
                M3 Rk = mulm(rotZ(0.35 * fk + spin * 0.4), mulm(rotX(0.5 + 0.31 * fk + spin), rotY(0.7 * fk - spin * 0.6)));
                float3 n = normalize(mulv(M, mulv(Rk, float3(0, 1, 0))));
                float radius = (0.86 + 0.052 * fk) * (1.0 + 0.025 * level + 0.012 * pulse);
                float w = 0.006 + 0.004 * frac(fk * 0.37);
                float rf = ringField(ro, rd, n, radius, w, 10.0 + 5.0 * fk, t * (0.6 + 0.25 * fk) * dirn * flow, 0.42 + 0.05 * sin(fk));
                acc += tint * rf * (0.5 + 0.03 * fk) * ud.z;
            }

            float ang = atan2(uv.y, uv.x);
            float2 dir = uv / max(r, 1e-4);
            float rad = max(r * 3.2 - t * 0.35 * flow, -2.0) + 3.0;
            float n1 = fbm(dir * rad * 1.9 + float2(0.0, t * 0.05));
            float ridge = pow(1.0 - abs(n1 * 2.0 - 1.0), 9.0);
            float radial = smoothstep(0.12, 0.3, r) * smoothstep(0.98, 0.5, r);
            acc += lerp(tint, white, 0.25) * ridge * radial * (0.55 + 0.5 * flow);

            float rays = pow(abs(sin(ang * 9.0 + t * 0.25 * flow + n1 * 3.0)), 30.0);
            acc += tint * rays * exp(-r * 3.4) * (0.5 + 0.5 * pulse + 0.6 * level);

            // Voice ripples: rings leave the core only while sound is really playing; strength is the measured level.
            float lv = smoothstep(0.02, 0.2, level);
            [unroll] for (int j = 0; j < 3; j++)
            {
                float ph = frac(t * 0.8 + float(j) / 3.0);
                float rr = 0.16 + ph * 0.72;
                acc += lerp(tint, white, 0.35) * lineGlow(r - rr, 0.008 + 0.022 * ph) * (1.0 - ph) * (1.0 - ph) * lv * (0.5 + level) * 1.3;
            }

            // State change: one shock wave travels out from the core and fades.
            float age = ud.w;
            if (age < 2.6)
            {
                float front = age * 0.85;
                float wave = lineGlow(r - front, 0.012 + 0.03 * age) * exp(-age * 1.7);
                acc += lerp(tint, white, 0.5) * wave * 1.1;
                acc += tint * exp(-r2 * 9.0) * exp(-age * 3.0) * 0.6;
            }

            [unroll] for (int m = 0; m < 4; m++)
            {
                float fk = float(m);
                float rr = 0.88 + 0.045 * fk;
                float dirn = (m % 2 == 0) ? 1.0 : -1.0;
                float a0 = ang - t * (0.10 + 0.04 * fk) * dirn * (0.4 + 0.6 * flow) - fk * 1.7;
                float gate = smoothstep(0.0, 0.25, sin(a0 * (1.0 + float(m % 2)) + 0.8)) * smoothstep(1.0, 0.55, abs(sin(a0 * 0.5)));
                acc += lerp(tint, float3(0.0, 0.78, 1.0), 0.18 + 0.1 * fk) * lineGlow(r - rr, 0.004 + 0.002 * fk) * gate * 0.75;
            }

            acc *= bright;
            float3 mapped = 1.0 - exp(-acc * 1.15);
            float a = clamp(max(max(mapped.r, mapped.g), mapped.b), 0.0, 1.0);
            return float4(mapped, a);
        }

        struct PVOut { float4 pos : SV_Position; float2 corner : TEXCOORD0; float4 color : COLOR0; };

        PVOut ParticleVS(uint vid : SV_VertexID, uint inst : SV_InstanceID)
        {
            static const float2 quad[6] = { float2(-1,-1), float2(1,-1), float2(-1,1), float2(-1,1), float2(1,-1), float2(1,1) };
            float4 s = seeds[inst];
            float t = ua.x;
            float flow = uc.x;
            float aspect = ua.y / max(ua.z, 1.0);
            float theta = s.z + t * s.w * (0.35 + 0.9 * flow);
            float rad = s.x * (1.0 + 0.04 * sin(t * 0.7 + s.z * 3.0)) * (1.0 + 0.03 * ud.x);
            float3 p = float3(cos(theta) * rad, 0.0, sin(theta) * rad);
            float node = frac(s.y * 7.13) * 6.2831853;
            p = mulv(rotY(node), mulv(rotX((s.y - 0.5) * 3.0), p));
            M3 M = mulm(rotZ(ub.z), mulm(rotY(ub.y), rotX(ub.x)));
            p = mulv(M, p);
            float depth = kCam - p.z;
            float2 uv = p.xy / depth / kFov;
            float near = clamp(1.0 - (depth - 2.8) / 2.4, 0.15, 1.0);
            float size = (1.4 + 2.6 * frac(s.z * 13.1)) * ud.y * (0.6 + 0.8 * near);
            float2 c = quad[vid];
            PVOut o;
            o.pos = float4(uv.x / aspect + c.x * size / ua.y, uv.y + c.y * size / ua.z, 0.0, 1.0);
            o.corner = c;
            float3 tint = palette(uc.y, uc.w, uc.z);
            float3 hot = lerp(tint, float3(1.0, 0.95, 0.8), frac(s.z * 5.7) * 0.5);
            float twinkle = 0.65 + 0.35 * sin(t * (1.5 + s.w * 3.0) + s.z * 20.0);
            o.color = float4(hot * near * twinkle * ua.w, near * twinkle);
            return o;
        }

        float4 ParticlePS(PVOut i) : SV_Target
        {
            float d = length(i.corner);
            float a = smoothstep(1.0, 0.0, d);
            a *= a;
            float3 c = i.color.rgb * a;
            return float4(c, clamp(max(max(c.r, c.g), c.b), 0.0, 1.0));
        }
        """;
}
