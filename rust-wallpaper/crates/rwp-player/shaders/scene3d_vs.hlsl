cbuffer Scene3DCB : register(b0) {
    row_major float4x4 g_world;
    row_major float4x4 g_view_proj;
    float3 g_cam_pos;
    float g_time;
    float3 g_sun_dir;
    float g_sun_intensity;
    float3 g_sun_color;
    float g_shadow_radius;
    float3 g_ambient;
    float g_emissive;
    float3 g_tint;
    float g_alpha;
    float g_roughness;
    float g_metallic;
    float g_flags; // bit 0=unlit, bit 1=skybox, bit 3=ring_shadow, bit 5=alpha_cutout
    float g_has_tex;
    float3 g_shadow_center;
    float g_shadow_pad;
};

struct VSIn {
    float3 pos : POSITION;
    float4 nrm : NORMAL;
    float2 uv  : TEXCOORD0;
};

struct VSOut {
    float4 sv_pos : SV_POSITION;
    float3 w_pos  : TEXCOORD0;
    float3 w_nrm  : TEXCOORD1;
    float2 uv     : TEXCOORD2;
};

VSOut main(VSIn i) {
    VSOut o;
    float4 wp = mul(float4(i.pos, 1.0), g_world);
    o.w_pos = wp.xyz;
    o.w_nrm = normalize(mul(float4(i.nrm.xyz, 0.0), g_world).xyz + float3(0.0, 1e-6, 0.0));
    o.uv = i.uv;

    uint fl = (uint)(g_flags + 0.5);
    if ((fl & 2u) != 0u) {
        // Skybox centered around camera, forced to far plane (z = w * 0.99999)
        float4 sp = mul(float4(wp.xyz + g_cam_pos, 1.0), g_view_proj);
        o.sv_pos = float4(sp.xy, sp.w * 0.99999, sp.w);
    } else {
        o.sv_pos = mul(wp, g_view_proj);
    }
    return o;
}
