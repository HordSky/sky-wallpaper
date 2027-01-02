cbuffer FxCB : register(b0) {
    float2 u_res;
    float2 u_mouse;      // [-1, 1]
    float  u_time;
    float  u_snow;       // 0 or 1
    float  u_leaves;     // 0 or 1
    float  u_trail_on;   // 0 or 1
    float  u_rain;       // 0 or 1
    float  u_stars;      // 0 or 1 (twinkling stars + shooting star streaks)
    float  u_pad1;
    float  u_pad2;
    float4 u_trail[16];  // 32 trail xy pairs packed as float4(x0,y0,x1,y1)
};

struct VSOut {
    float4 pos   : SV_POSITION;
    float2 uv    : TEXCOORD0;
    float  alpha : TEXCOORD1;
    float  kind  : TEXCOORD2;
    float3 tint  : TEXCOORD3;
};

float hash11(float p) {
    p = frac(p * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return frac(p);
}

VSOut main(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
    static const float2 corners[6] = {
        float2(-1.0, -1.0), float2(-1.0,  1.0), float2( 1.0, -1.0),
        float2( 1.0, -1.0), float2(-1.0,  1.0), float2( 1.0,  1.0)
    };
    float2 c = corners[vid];
    float aspect = u_res.y / max(u_res.x, 1.0);
    VSOut o;
    o.pos = float4(2.0, 2.0, 0.0, 1.0);
    o.uv = c;
    o.alpha = 0.0;
    o.kind = 0.0;
    o.tint = float3(1.0, 1.0, 1.0);

    if (iid < 160) {
        if (u_snow < 0.5) return o;
        float fi = (float)iid;
        float s1 = hash11(fi * 1.13 + 0.17);
        float s2 = hash11(fi * 2.71 + 0.53);
        float s3 = hash11(fi * 4.37 + 0.91);
        float depth = lerp(0.35, 1.45, s3);
        float px = frac(s1 + sin(u_time * 0.4 + fi) * 0.025 + u_time * 0.008 * (s2 - 0.5) - u_mouse.x * 0.06 * depth);
        float py = frac(s2 - u_time * lerp(0.03, 0.12, s3) + u_mouse.y * 0.04 * depth);
        float size = lerp(0.003, 0.011, s3 * s3);
        float2 center = float2(px, py) * 2.0 - 1.0;
        o.pos = float4(center + float2(c.x * size * aspect, c.y * size), 0.0, 1.0);
        o.alpha = lerp(0.22, 0.78, s3) * (0.7 + 0.3 * sin(u_time * 2.3 + fi));
        o.kind = 0.0;
        o.tint = lerp(float3(0.70, 0.95, 1.0), float3(1.0, 0.96, 0.92), s1);
    } else if (iid < 192) {
        if (u_leaves < 0.5) return o;
        float fi = (float)(iid - 160);
        float s1 = hash11(fi * 3.11 + 5.7);
        float s2 = hash11(fi * 5.29 + 1.3);
        float s3 = hash11(fi * 7.17 + 2.9);
        float px = frac(s1 + u_time * lerp(0.02, 0.055, s3) + sin(u_time * 1.4 + fi) * 0.02 - u_mouse.x * 0.09);
        float py = frac(s2 - u_time * lerp(0.025, 0.075, s2) + u_mouse.y * 0.06);
        float ang = u_time * lerp(0.8, 2.2, s3) + fi;
        float ca = cos(ang); float sa = sin(ang);
        float2 rc = float2(c.x * ca - c.y * sa, c.x * sa + c.y * ca);
        float size = lerp(0.010, 0.022, s3);
        float2 center = float2(px, py) * 2.0 - 1.0;
        o.pos = float4(center + float2(rc.x * size * aspect, rc.y * size), 0.0, 1.0);
        o.alpha = lerp(0.35, 0.78, s3);
        o.kind = 1.0;
        o.tint = lerp(float3(0.35, 0.95, 0.85), float3(0.95, 0.78, 0.92), step(0.55, s2));
    } else if (iid < 224) {
        if (u_trail_on < 0.5) return o;
        uint ti = (iid - 192) & 31u;
        float4 pair = u_trail[ti >> 1];
        float2 p = ((ti & 1u) == 0u) ? pair.xy : pair.zw;
        float age = (float)ti / 31.0;
        float size = lerp(0.030, 0.006, age);
        o.pos = float4(p + float2(c.x * size * aspect, c.y * size), 0.0, 1.0);
        o.alpha = (1.0 - age) * (1.0 - age) * 0.72;
        o.kind = 2.0;
        o.tint = lerp(float3(0.55, 1.0, 0.88), float3(0.28, 0.82, 1.0), age);
    } else if (iid < 416) {
        if (u_rain < 0.5) return o;
        float fi = (float)(iid - 224);
        float s1 = hash11(fi * 2.13 + 9.1);
        float s2 = hash11(fi * 4.81 + 3.7);
        float s3 = hash11(fi * 6.37 + 0.4);
        float spd = lerp(0.9, 2.2, s3);
        float px = frac(s1 - u_time * spd * 0.10 - u_mouse.x * 0.02);
        float py = frac(s2 - u_time * spd + u_mouse.y * 0.015);
        float w = lerp(0.0011, 0.0020, s3);
        float h = lerp(0.038, 0.095, s3);
        float2 rc = float2(c.x * w * aspect + c.y * h * 0.08, c.y * h);
        float2 center = float2(px, py) * 2.0 - 1.0;
        o.pos = float4(center + rc, 0.0, 1.0);
        o.alpha = lerp(0.14, 0.42, s3);
        o.kind = 0.0;
        o.tint = float3(0.75, 0.86, 1.0);
    } else if (iid < 426) {
        // Long glowing diagonal shooting star streaks across the night sky (iid 416..426)
        if (u_stars < 0.5) return o;
        float fi = (float)(iid - 416);
        float period = lerp(4.2, 8.5, hash11(fi * 3.7 + 1.1));
        float phase = frac((u_time + fi * 1.9) / period);
        float vis = smoothstep(0.0, 0.08, phase) * (1.0 - smoothstep(0.55, 0.85, phase));
        float sx = lerp(0.05, 1.15, hash11(fi * 7.3 + 2.4)) - phase * lerp(0.55, 0.85, hash11(fi * 2.9));
        float sy = lerp(0.98, 0.58, hash11(fi * 5.1 + 0.8)) - phase * lerp(0.32, 0.52, hash11(fi * 4.1));
        float len = lerp(0.14, 0.28, hash11(fi * 6.3 + 3.2));
        float th = lerp(0.003, 0.0055, hash11(fi * 1.7));
        // Diagonal tail pointing up-right
        float2 dir = normalize(float2(-1.6, -0.78));
        float2 nrm = float2(-dir.y, dir.x);
        float2 pos = float2(sx * 2.0 - 1.0, sy * 2.0 - 1.0)
            + dir * (c.x * len)
            + nrm * (c.y * th);
        o.pos = float4(pos, 0.0, 1.0);
        o.uv = float2(c.x, c.y);
        o.alpha = vis * lerp(0.55, 0.95, hash11(fi * 8.9));
        o.kind = 3.0; // streak gradient
        o.tint = lerp(float3(0.62, 0.88, 1.0), float3(1.0, 0.97, 0.92), saturate(c.x * 0.5 + 0.5));
    } else {
        // Twinkling sky stars (iid 426..522 = 96 stars in upper sky)
        if (u_stars < 0.5) return o;
        float fi = (float)(iid - 426);
        float s1 = hash11(fi * 1.91 + 11.3);
        float s2 = hash11(fi * 3.47 + 5.1);
        float s3 = hash11(fi * 5.83 + 2.7);
        float px = frac(s1 - u_mouse.x * 0.015);
        float py = lerp(0.34, 0.99, s2) + u_mouse.y * 0.01;
        float size = lerp(0.0035, 0.011, s3 * s3);
        float twinkle = 0.35 + 0.65 * pow(0.5 + 0.5 * sin(u_time * lerp(1.5, 4.2, s3) + fi * 2.1), 2.0);
        float2 center = float2(px, py) * 2.0 - 1.0;
        o.pos = float4(center + float2(c.x * size * aspect, c.y * size), 0.0, 1.0);
        o.alpha = twinkle * lerp(0.40, 0.95, s3);
        o.kind = 0.0;
        o.tint = lerp(float3(0.68, 0.90, 1.0), float3(1.0, 0.98, 0.90), s1);
    }
    return o;
}
