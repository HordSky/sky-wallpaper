struct VSOut {
    float4 pos   : SV_POSITION;
    float2 uv    : TEXCOORD0;
    float  alpha : TEXCOORD1;
    float  kind  : TEXCOORD2;
    float3 tint  : TEXCOORD3;
};

float4 main(VSOut inp) : SV_TARGET {
    float2 uv = inp.uv;
    if (inp.kind > 2.5) {
        // Long diagonal shooting star streak (un-premultiplied for SRC_ALPHA additive).
        float head = smoothstep(-1.0, 0.92, uv.x);
        float core = exp(-uv.y * uv.y * 9.0);
        float a = saturate(head * head * core * inp.alpha);
        return float4(inp.tint * 1.3, a);
    }
    if (inp.kind > 0.5 && inp.kind < 1.5) {
        float shape = saturate(1.0 - length(float2(uv.x * 1.8, uv.y * 0.95)));
        float a = saturate(smoothstep(0.0, 0.45, shape) * inp.alpha);
        return float4(inp.tint, a);
    }
    float d = length(uv);
    float glow = exp(-d * d * (inp.kind > 1.5 ? 4.2 : 5.6)) * saturate(1.0 - d);
    float a = saturate(glow * inp.alpha);
    return float4(inp.tint, a);
}
