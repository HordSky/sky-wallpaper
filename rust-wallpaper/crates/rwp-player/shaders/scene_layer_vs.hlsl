cbuffer LayerCB : register(b0) {
    float2 u_canvas;
    float2 u_mouse;       // smoothed cursor in [-1, 1]
    float2 u_quad_center; // WE canvas coords centered at (0,0), Y up
    float2 u_quad_size;   // width, height in canvas pixels (negative = flip)
    float2 u_parallax;    // layer parallaxDepth * parallaxAmount
    float  u_time;
    float  u_alpha;
    float  u_wave_amp;
    float  u_shake_amp;
    float  u_hover;       // 0..1 hover zoom factor
    float  u_seed;
    float  u_rot_z;       // radians, Z rotation
    float  u_pad0;
    float  u_pad1;
    float  u_pad2;
    uint   u_flags;
    float3 u_pad_fx;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut main(uint vid : SV_VertexID) {
    // Clockwise winding for default D3D11 back-face culling
    static const float2 corners[6] = {
        float2(-0.5, -0.5), float2(-0.5,  0.5), float2( 0.5, -0.5),
        float2( 0.5, -0.5), float2(-0.5,  0.5), float2( 0.5,  0.5)
    };
    float2 c = corners[vid];
    float2 uv = float2(c.x + 0.5, 0.5 - c.y);

    // Subtle organic breathing / wind sway from WE shake/foliagesway effect (2-harmonic)
    float sway_x = (sin(u_time * 1.15 + u_seed * 6.28) * 0.68 + sin(u_time * 2.35 + u_seed * 11.4) * 0.32) * u_shake_amp * u_canvas.x;
    float sway_y = (cos(u_time * 0.85 + u_seed * 4.13) * 0.72 + cos(u_time * 1.75 + u_seed * 8.9) * 0.28) * u_shake_amp * u_canvas.y * 0.7;

    // Interactive cursor parallax (calibrated to bleed margin)
    float2 par_off = -u_mouse * u_parallax * u_canvas * 0.065;

    float scale = 1.0 + u_hover * 0.12;
    float2 local = c * u_quad_size * scale;
    float cr = cos(u_rot_z);
    float sr = sin(u_rot_z);
    float2 rotated = float2(local.x * cr - local.y * sr, local.x * sr + local.y * cr);
    float2 world = u_quad_center + rotated + par_off + float2(sway_x, sway_y);

    VSOut o;
    o.pos = float4(world.x / (u_canvas.x * 0.5), world.y / (u_canvas.y * 0.5), 0.0, 1.0);
    o.uv = uv;
    return o;
}
