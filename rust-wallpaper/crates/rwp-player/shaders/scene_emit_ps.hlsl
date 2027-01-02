Texture2D g_tex : register(t0);
SamplerState g_samp : register(s0);

struct VSOut {
    float4 pos     : SV_POSITION;
    float2 uv      : TEXCOORD0;
    float  alpha   : TEXCOORD1;
    float  mode    : TEXCOORD2;
    float3 tint    : TEXCOORD3;
    float  has_tex : TEXCOORD4;
};

float4 main(VSOut inp) : SV_TARGET {
    float2 uv = inp.uv;
    if (inp.has_tex > 0.5) {
        float2 tuv = float2(uv.x * 0.5 + 0.5, 0.5 - uv.y * 0.5);
        float4 tc = g_tex.Sample(g_samp, tuv);
        float a = tc.a * inp.alpha;
        if (a <= 0.004) discard;
        return float4(tc.rgb * inp.tint, a);
    }
    if (inp.has_tex < -0.5) {
        // 3D star/sun corona halo + subtle 4-point diffraction flare (un-premultiplied for SRC_ALPHA additive).
        float d = length(uv);
        float outer = exp(-d * d * 7.5) * saturate(1.0 - d);
        float sx = exp(-abs(uv.y) * 28.0) * exp(-abs(uv.x) * 3.4);
        float sy = exp(-abs(uv.x) * 28.0) * exp(-abs(uv.y) * 3.4);
        float flare = (sx + sy) * 0.55 * saturate(1.0 - d);
        float a = saturate((outer + flare) * inp.alpha);
        return float4(inp.tint, a);
    }
    if (inp.mode > 0.5) {
        // Streak / curved star-trail arc: bright head (+x), smooth fading tail (-x), soft radial core.
        // Output un-premultiplied RGB because add_blend uses (SRC_ALPHA, ONE).
        float along = smoothstep(-1.0, 0.88, uv.x);
        float core = exp(-uv.y * uv.y * 5.2);
        float a = saturate(along * core * inp.alpha);
        return float4(inp.tint * 1.25, a);
    }
    float d = length(uv);
    float glow = exp(-d * d * 5.2) * saturate(1.0 - d);
    float a = saturate(glow * inp.alpha);
    return float4(inp.tint, a);
}
