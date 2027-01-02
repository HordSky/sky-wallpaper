cbuffer LayerCB : register(b0) {
    float2 u_canvas;
    float2 u_mouse;
    float2 u_quad_center;
    float2 u_quad_size;
    float2 u_parallax;
    float  u_time;
    float  u_alpha;
    float  u_wave_amp;
    float  u_shake_amp;
    float  u_hover;
    float  u_seed;
    float  u_rot_z;
    float  u_tint_r;
    float  u_tint_g;
    float  u_tint_b;
    uint   u_flags;
    float3 u_pad_fx;
};

Texture2D<float4> t_layer : register(t0);
SamplerState      s_lin   : register(s0);

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

float hash12(float2 p) {
    float3 p3 = frac(float3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return frac((p3.x + p3.y) * p3.z);
}

float4 main(VSOut inp) : SV_TARGET {
    float2 uv = inp.uv;
    if ((u_flags & 128u) != 0u) {
        uv.x = frac(uv.x + u_time * 0.02);
    }
    float shimmer = 0.0;
    if (u_wave_amp > 0.0001) {
        float w1 = sin(uv.y * 16.0 + u_time * 2.1 + u_seed * 5.0);
        float w2 = cos(uv.x * 11.0 - u_time * 1.4 + u_seed * 3.0);
        float mask_y = smoothstep(0.03, 0.90, uv.y) * smoothstep(0.0, 0.08, 1.0 - uv.y);
        float mask_x = smoothstep(0.0, 0.07, uv.x) * smoothstep(0.0, 0.07, 1.0 - uv.x);
        float mask = mask_y * mask_x;
        uv.x = saturate(uv.x + (w1 * 0.65 + w2 * 0.35) * u_wave_amp * mask);
        uv.y = saturate(uv.y + (w2 * 0.30) * u_wave_amp * mask);
        shimmer = pow(saturate(w1 * w2 * 0.5 + 0.5), 6.0) * 0.042 * mask;
    }

    float4 col;
    if ((u_flags & 16u) != 0u) {
        // 5-tap soft cross blur for WE blur / blurprecise layers
        float2 off = float2(0.0028, 0.0028 * (u_canvas.x / max(u_canvas.y, 1.0)));
        col = t_layer.Sample(s_lin, uv) * 0.40
            + t_layer.Sample(s_lin, saturate(uv + float2(off.x, 0.0))) * 0.15
            + t_layer.Sample(s_lin, saturate(uv - float2(off.x, 0.0))) * 0.15
            + t_layer.Sample(s_lin, saturate(uv + float2(0.0, off.y))) * 0.15
            + t_layer.Sample(s_lin, saturate(uv - float2(0.0, off.y))) * 0.15;
    } else {
        col = t_layer.Sample(s_lin, uv);
    }

    // Lightweight radial god rays (6 taps) for WE godrays effect
    if ((u_flags & 64u) != 0u) {
        float2 ray_origin = float2(0.5, 0.10);
        float2 delta = (uv - ray_origin) * (1.0 / 6.0) * 0.55;
        float2 suv = uv;
        float3 acc = float3(0.0, 0.0, 0.0);
        float decay = 1.0;
        [unroll]
        for (int i = 0; i < 6; ++i) {
            suv = saturate(suv - delta);
            float3 s = t_layer.Sample(s_lin, suv).rgb;
            float lum = dot(s, float3(0.299, 0.587, 0.114));
            acc += s * smoothstep(0.35, 1.0, lum) * decay;
            decay *= 0.80;
        }
        col.rgb += acc * 0.08;
    }

    col.rgb = col.rgb * float3(u_tint_r, u_tint_g, u_tint_b) + shimmer * col.a;

    float alpha_mul = u_alpha;
    if ((u_flags & 8u) != 0u) {
        float p = 0.88 + 0.12 * sin(u_time * 2.2 + u_seed * 6.28318);
        col.rgb *= p;
        alpha_mul *= (0.92 + 0.08 * sin(u_time * 2.2 + u_seed * 6.28318));
    }
    if ((u_flags & 32u) != 0u) {
        float g = (hash12(inp.pos.xy + frac(u_time * 7.3) * 193.7) - 0.5) * 0.045;
        col.rgb = saturate(col.rgb + g);
    }
    col.a *= alpha_mul;
    return col;
}
