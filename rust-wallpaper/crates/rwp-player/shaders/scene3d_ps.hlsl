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
    float g_flags;
    float g_has_tex;
    float3 g_shadow_center;
    float g_shadow_pad;
};

Texture2D g_tex : register(t0);
SamplerState g_samp : register(s0);

struct VSOut {
    float4 sv_pos : SV_POSITION;
    float3 w_pos  : TEXCOORD0;
    float3 w_nrm  : TEXCOORD1;
    float2 uv     : TEXCOORD2;
};

float3 aces_tonemap(float3 x) {
    float a = 2.51, b = 0.03, c = 2.43, d = 0.59, e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

float sphere_shadow(float3 p, float3 ldir, float r) {
    if (r <= 0.001) return 1.0;
    float b = dot(p, ldir);
    if (b >= 0.0) return 1.0; // Facing sun, planet is behind the ray
    float3 perp = p - b * ldir;
    float d = length(perp);
    return smoothstep(r * 0.96, r * 1.06, d);
}

float4 main(VSOut i) : SV_TARGET {
    uint fl = (uint)(g_flags + 0.5);
    float2 sample_uv = i.uv;
    if ((fl & 2u) != 0u) {
        // Lấy mẫu skybox theo hướng cầu (equirectangular) từ w_pos:
        // loại bỏ triệt để đường nối ngang / UV tràn ngoài [0, 1] trên mọi skybox 3D của WE.
        float3 sd = normalize(i.w_pos);
        sample_uv = float2(
            atan2(sd.z, sd.x) * 0.15915494 + 0.5,
            0.5 - asin(clamp(sd.y, -1.0, 1.0)) * 0.31830989
        );
    }
    float4 tex = (g_has_tex > 0.5) ? g_tex.Sample(g_samp, sample_uv) : float4(1.0, 1.0, 1.0, 1.0);
    float out_a = tex.a * g_alpha;
    if ((fl & 32u) != 0u && out_a < 0.12) discard;

    float3 albedo = tex.rgb * g_tint;

    // Skybox / sun / unlit glow
    if ((fl & 1u) != 0u) {
        if ((fl & 2u) == 0u && g_emissive > 1.2) {
            // Giữ nguyên 100% độ bão hòa màu thật của từng sao/đèn (trắng / cam / đỏ),
            // không đẩy quá ngưỡng ACES làm bạc trắng bề mặt.
            float3 N_u = normalize(i.w_nrm);
            float3 V_u = normalize(g_cam_pos - i.w_pos);
            float ndv = saturate(abs(dot(N_u, V_u)));
            float shade = 0.82 + 0.36 * pow(ndv, 1.4);
            return float4(saturate(albedo * shade), saturate(out_a));
        }
        float3 col = albedo * max(g_emissive, 1.0);
        return float4(aces_tonemap(col), saturate(out_a));
    }

    float3 N = normalize(i.w_nrm);
    float3 V = normalize(g_cam_pos - i.w_pos);
    float3 L = normalize(g_sun_dir);
    bool double_sided = (fl & 4u) != 0u;
    bool ring_shadow = (fl & 8u) != 0u;
    bool is_ring = (fl & 64u) != 0u;

    // Vành băng của WE ấm/ngả be hơn sau ACES; bù nhẹ cho khớp preview.gif
    if (is_ring) albedo *= float3(1.09, 1.07, 1.02);

    if (double_sided && dot(N, V) < 0.0) {
        N = -N;
    }

    float ndl;
    if (is_ring) {
        // Translucent ice/dust rings receive light from both sides + subtle forward scatter
        float scatter = pow(saturate(dot(-V, L)), 3.0) * 0.18;
        ndl = saturate(abs(dot(N, L)) * 0.68 + 0.32 + scatter);
    } else {
        // Lambert với wrap rất nhẹ để có terminator mềm tự nhiên
        ndl = saturate((dot(N, L) + 0.05) / 1.05);
    }

    float sh = ring_shadow ? sphere_shadow(i.w_pos - g_shadow_center, L, g_shadow_radius) : 1.0;

    float3 H = normalize(L + V);
    float shin = lerp(96.0, 6.0, saturate(g_roughness));
    float spec_k = pow(saturate(dot(N, H)), shin) * lerp(0.05, 0.58, saturate(g_metallic)) * (1.0 - saturate(g_roughness) * 0.7);

    // Viền khí quyển Fresnel mềm cho hành tinh có chiếu sáng (áp dụng chung cho cả kho 3D WE).
    float fres = pow(1.0 - saturate(dot(N, V)), 3.4);
    float3 atmo_tint = lerp(g_sun_color, float3(0.74, 0.86, 1.0), 0.32);
    float3 rim = (is_ring || ring_shadow) ? float3(0.0, 0.0, 0.0) : (atmo_tint * fres * saturate(dot(N, L) * 0.82 + 0.18) * 0.16);

    // Subtle warm bounce fill on shaded hemisphere so planets don't crush to flat pure black
    float3 bounce = (is_ring) ? float3(0.0, 0.0, 0.0) : (albedo * g_sun_color * 0.025 * (1.0 - ndl));
    float3 diff = albedo * (g_ambient + g_sun_color * g_sun_intensity * ndl * sh) + bounce;
    float3 spec = g_sun_color * g_sun_intensity * spec_k * sh;
    float3 emit = albedo * g_emissive;

    float3 col = aces_tonemap(diff + spec + rim + emit);
    // Boost ring opacity subtly where illuminated so dust bands read crisply against space
    if (is_ring) {
        out_a = saturate(out_a * (0.74 + 0.36 * sh));
    }
    return float4(col, saturate(out_a));
}
