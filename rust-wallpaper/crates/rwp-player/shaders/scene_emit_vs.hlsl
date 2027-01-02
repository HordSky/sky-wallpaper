cbuffer EmitterCB : register(b0) {
    float2 u_canvas;
    float2 u_mouse;
    float  u_time;
    float  u_kind;       // 0=sprite, 1=streak, 2=vortex_arc (star trails), 3=cursor_trail
    float  u_seed;
    float  u_parallax;
    float2 u_origin;     // canvas coords centered at (0,0), Y up
    float2 u_spread;     // box/sphere half-extent in canvas px
    float2 u_radius;     // (min, max) radius in canvas px
    float2 u_vel;        // velocity in canvas px/s
    float  u_speed;      // angular speed or speed multiplier
    float  u_size_min;   // particle size in canvas px
    float  u_size_max;
    float  u_arc_len;    // radians (vortex) or streak length multiplier
    float  u_lifetime;
    float  u_alpha;
    float  u_par_amt;
    float  u_par_inf;
    float3 u_color0;
    float  u_has_tex;    // > 0.5 when real particle texture is bound to t0
    float3 u_color1;
    float  u_pad1;
    float4 u_trail[16];  // 32 cursor trail xy pairs in NDC
};

struct VSOut {
    float4 pos     : SV_POSITION;
    float2 uv      : TEXCOORD0;
    float  alpha   : TEXCOORD1;
    float  mode    : TEXCOORD2; // 0=glow dot, 1=streak/arc
    float3 tint    : TEXCOORD3;
    float  has_tex : TEXCOORD4;
};

float hash11(float p) {
    p = frac(p * 0.1031);
    p *= p + 33.33;
    p *= p + p;
    return frac(p);
}

VSOut main(uint vid : SV_VertexID, uint iid : SV_InstanceID) {
    // Clockwise quad (or strip segments for vortex arc!)
    static const float2 corners[6] = {
        float2(-1.0, -1.0), float2(-1.0,  1.0), float2( 1.0, -1.0),
        float2( 1.0, -1.0), float2(-1.0,  1.0), float2( 1.0,  1.0)
    };
    float2 half_c = u_canvas * 0.5;
    float2 par_off = -u_mouse * u_parallax * u_par_amt * (1.0 + u_par_inf) * u_canvas * 0.065;

    VSOut o;
    o.pos = float4(2.0, 2.0, 0.0, 1.0);
    o.uv = float2(0.0, 0.0);
    o.alpha = 0.0;
    o.mode = 0.0;
    o.tint = u_color0;
    o.has_tex = u_has_tex;

    float fi = (float)iid;
    float s1 = hash11(fi * 1.13 + u_seed * 13.7 + 0.17);
    float s2 = hash11(fi * 2.71 + u_seed * 7.3 + 0.53);
    float s3 = hash11(fi * 4.37 + u_seed * 3.1 + 0.91);
    float s4 = hash11(fi * 6.19 + u_seed * 19.3 + 0.37);

    int k = (int)(u_kind + 0.5);

    if (k == 2) {
        // EMITTER_VORTEX_ARC: curved concentric star trails (16 segments = 96 verts per arc!)
        uint seg_idx = vid / 6u;
        uint lv = vid % 6u;
        const float segs = 16.0;
        float t0 = (float)seg_idx / segs;
        float t1 = (float)(seg_idx + 1u) / segs;
        float u_seg = (lv == 0u || lv == 1u || lv == 4u) ? t0 : t1;
        // Clockwise winding in D3D11 (Y up): inner/outer flipped vs (cos,sin) tangent
        float v_seg = (lv == 0u || lv == 2u || lv == 3u) ? 1.0 : -1.0;

        float r_min = max(u_radius.x, 40.0);
        float r_max = max(u_radius.y, r_min + 60.0);
        // Slightly denser toward outer sky like real long-exposure star trails
        float rad = lerp(r_min, r_max, pow(s1, 0.72));
        float base_ang = s2 * 6.2831853;
        float omega = u_speed * lerp(0.65, 1.35, s3);
        float arc = u_arc_len * lerp(0.35, 1.25, s4);
        // u_seg = 1 is bright leading head, u_seg = 0 is fading tail
        float ang = base_ang + u_time * omega + (u_seg - 1.0) * arc;
        float half_th = lerp(u_size_min, u_size_max, s3 * s3) * 0.5;
        float rr = rad + v_seg * half_th;
        float2 wpos = u_origin + float2(cos(ang), sin(ang)) * rr + par_off;

        // Soft fade-in/out along lifetime cycle so arcs gently shimmer
        float life = max(u_lifetime, 4.0);
        float age = frac(u_time / life + s4);
        float fade = smoothstep(0.0, 0.15, age) * (1.0 - smoothstep(0.85, 1.0, age));

        o.pos = float4(wpos / half_c, 0.0, 1.0);
        o.uv = float2(u_seg * 2.0 - 1.0, v_seg);
        o.alpha = u_alpha * lerp(0.28, 0.92, s3) * fade;
        o.mode = 1.0;
        o.tint = lerp(u_color0, u_color1, s2);
        return o;
    }

    float2 c = corners[vid];

    if (k == 3) {
        // EMITTER_CURSOR_TRAIL: seamless miter-joined glowing ribbon strip (zero teeth/gaps on curves)
        uint ti = iid & 31u;
        if (ti >= 31u) {
            return o;
        }
        uint ti_p0 = (ti > 0u) ? (ti - 1u) : 0u;
        uint ti_n1 = min(ti + 2u, 31u);
        uint ti_n0 = ti + 1u;

        float4 pr0 = u_trail[ti >> 1];
        float2 p0 = ((ti & 1u) == 0u) ? pr0.xy : pr0.zw;
        float4 pr1 = u_trail[ti_n0 >> 1];
        float2 p1 = ((ti_n0 & 1u) == 0u) ? pr1.xy : pr1.zw;
        float4 prp = u_trail[ti_p0 >> 1];
        float2 pp = ((ti_p0 & 1u) == 0u) ? prp.xy : prp.zw;
        float4 prn = u_trail[ti_n1 >> 1];
        float2 pn = ((ti_n1 & 1u) == 0u) ? prn.xy : prn.zw;

        float2 s0 = (p0 - p1) * half_c;
        float seg_len = length(s0);
        float move_fade = smoothstep(0.8, 10.0, seg_len);

        // Smooth tangents at both endpoints so adjacent quads share the EXACT same edge!
        float2 t0 = (pp - p1) * half_c;
        float2 t1 = (p0 - pn) * half_c;
        float l0 = length(t0);
        float l1 = length(t1);
        float2 d0 = (l0 > 0.001) ? (t0 / l0) : float2(1.0, 0.0);
        float2 d1 = (l1 > 0.001) ? (t1 / l1) : d0;
        float2 n0 = float2(-d0.y, d0.x);
        float2 n1 = float2(-d1.y, d1.x);

        float age0 = (float)ti / 31.0;
        float age1 = (float)(ti + 1u) / 31.0;
        float max_w = min(u_size_max * 0.24, 14.0);
        float min_w = min(max(u_size_min * 0.16, 1.0), 4.0);
        float w0 = lerp(max_w, min_w, age0) * move_fade;
        float w1 = lerp(max_w, min_w, age1) * move_fade;

        // c.x > 0 = leading edge (p0), c.x < 0 = trailing edge (p1)
        bool is_head = (c.x > 0.0);
        float2 ep = is_head ? (p0 * half_c) : (p1 * half_c);
        float2 en = is_head ? n0 : n1;
        float ew = is_head ? w0 : w1;
        float age = is_head ? age0 : age1;
        float tip_taper = smoothstep(0.0, 0.08, age);
        float2 world = ep + en * (c.y * ew * (0.45 + 0.55 * tip_taper));

        o.pos = float4(world / half_c, 0.0, 1.0);
        o.uv = float2(0.55, c.y);
        o.alpha = (1.0 - age) * (1.0 - age) * u_alpha * 0.34 * move_fade * tip_taper;
        o.mode = 1.0;
        o.has_tex = 0.0;
        o.tint = lerp(u_color0, u_color1, age);
        return o;
    }

    float life = max(u_lifetime, 0.4);
    float age = frac(u_time / life + s4);
    float fade = smoothstep(0.0, 0.12, age) * (1.0 - smoothstep(0.82, 1.0, age));
    float spd_mul = lerp(0.6, 1.4, s3);

    // Start position within spread box
    float2 start = u_origin + float2((s1 - 0.5) * 2.0 * u_spread.x, (s2 - 0.5) * 2.0 * u_spread.y);
    float2 move = u_vel * spd_mul * (age * life);
    // Subtle organic sway for slow sprites
    if (k == 0) {
        move.x += sin(u_time * (0.7 + s3) + fi) * 28.0 * (1.0 - saturate(length(u_vel) / 800.0));
    }
    float2 wpos = start + move + par_off;

    // Wrap smoothly inside canvas + margin so screen stays evenly filled
    float2 box_w = max(u_spread * 2.0, u_canvas * 1.12);
    float2 rel = wpos - u_origin;
    rel = fmod(rel + box_w * 0.5, box_w);
    if (rel.x < 0.0) rel.x += box_w.x;
    if (rel.y < 0.0) rel.y += box_w.y;
    wpos = u_origin + rel - box_w * 0.5;

    float sz = lerp(u_size_min, u_size_max, s3 * s3);

    if (k == 1) {
        // EMITTER_STREAK: align elongated quad along velocity direction (rain, shooting stars, wind)
        float vlen = length(u_vel);
        float2 dir = (vlen > 1.0) ? (u_vel / vlen) : float2(-0.88, -0.46);
        float2 nrm = float2(-dir.y, dir.x);
        float len = max(sz * u_arc_len, 18.0);
        float th = max(sz * 0.35, 1.4);
        float2 p = wpos + dir * (c.x * len) + nrm * (c.y * th);
        o.pos = float4(p / half_c, 0.0, 1.0);
        o.uv = c;
        o.alpha = u_alpha * lerp(0.32, 0.92, s3) * fade;
        o.mode = 1.0;
        o.tint = lerp(u_color0, u_color1, s1);
        return o;
    }

    // EMITTER_SPRITE: soft glowing dot / bokeh / star / petal
    float twinkle = 0.55 + 0.45 * sin(u_time * lerp(1.2, 4.0, s3) + fi * 2.3);
    o.pos = float4((wpos + c * sz) / half_c, 0.0, 1.0);
    o.uv = c;
    o.alpha = u_alpha * lerp(0.28, 0.92, s3) * fade * twinkle;
    o.mode = 0.0;
    o.tint = lerp(u_color0, u_color1, s2);
    return o;
}
