// Three-layer semantic segmentation frosted-glass pixel shader outputting premultiplied BGRA.

cbuffer SemanticGlassConstants : register(b0)
{
    float2 texel_size;
    float bg_opacity;
    float text_opacity;
    float image_opacity;
    float blur_radius;
    float2 _pad;
};

Texture2D<float4> src_tex : register(t0);
SamplerState linear_samp : register(s0);

struct VsOut
{
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VsOut vs_main(uint vid : SV_VertexID)
{
    VsOut output;
    float2 uv = float2((vid << 1) & 2, vid & 2);
    output.uv = uv;
    output.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return output;
}

// Normalizes captured B8G8R8A8_UNORM texels across legacy Win32 GDI surfaces (which often write
// A = 0 for opaque pixels) and modern premultiplied Direct2D / WebView2 surfaces.
float3 sample_source_rgb(float2 sample_uv)
{
    float4 raw = src_tex.SampleLevel(linear_samp, sample_uv, 0.0);
    if (raw.a > 0.004 && raw.a < 0.999)
    {
        return saturate(raw.rgb / raw.a);
    }
    return saturate(raw.rgb);
}

float compute_luminance(float3 c)
{
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

float compute_saturation(float3 c)
{
    float c_max = max(c.r, max(c.g, c.b));
    float c_min = min(c.r, min(c.g, c.b));
    return (c_max - c_min) / max(c_max, 0.001);
}

float4 ps_main(VsOut input) : SV_Target
{
    float3 c00 = sample_source_rgb(input.uv + float2(-1.0, -1.0) * texel_size);
    float3 c10 = sample_source_rgb(input.uv + float2( 0.0, -1.0) * texel_size);
    float3 c20 = sample_source_rgb(input.uv + float2( 1.0, -1.0) * texel_size);
    float3 c01 = sample_source_rgb(input.uv + float2(-1.0,  0.0) * texel_size);
    float3 rgb = sample_source_rgb(input.uv);
    float3 c21 = sample_source_rgb(input.uv + float2( 1.0,  0.0) * texel_size);
    float3 c02 = sample_source_rgb(input.uv + float2(-1.0,  1.0) * texel_size);
    float3 c12 = sample_source_rgb(input.uv + float2( 0.0,  1.0) * texel_size);
    float3 c22 = sample_source_rgb(input.uv + float2( 1.0,  1.0) * texel_size);

    float l00 = compute_luminance(c00);
    float l10 = compute_luminance(c10);
    float l20 = compute_luminance(c20);
    float l01 = compute_luminance(c01);
    float l11 = compute_luminance(rgb);
    float l21 = compute_luminance(c21);
    float l02 = compute_luminance(c02);
    float l12 = compute_luminance(c12);
    float l22 = compute_luminance(c22);

    float gx = (l20 + 2.0 * l21 + l22) - (l00 + 2.0 * l01 + l02);
    float gy = (l02 + 2.0 * l12 + l22) - (l00 + 2.0 * l10 + l20);
    float sobel_g = sqrt(gx * gx + gy * gy);

    float luma_max = max(
        max(max(l00, l10), max(l20, l01)),
        max(max(l11, l21), max(max(l02, l12), l22))
    );
    float luma_min = min(
        min(min(l00, l10), min(l20, l01)),
        min(min(l11, l21), min(min(l02, l12), l22))
    );
    float local_contrast = luma_max - luma_min;

    float sat = compute_saturation(rgb);
    float sat_avg = (
        compute_saturation(c00) + compute_saturation(c10) + compute_saturation(c20) +
        compute_saturation(c01) + sat                     + compute_saturation(c21) +
        compute_saturation(c02) + compute_saturation(c12) + compute_saturation(c22)
    ) * (1.0 / 9.0);

    // 1. Image layer
    float img_weight = saturate(max(
        smoothstep(0.22, 0.42, sat),
        smoothstep(0.18, 0.35, sat_avg)
    ));

    // 2. Text & geometric line layer
    float edge_response = saturate(max(
        smoothstep(0.12, 0.30, sobel_g),
        smoothstep(0.18, 0.38, local_contrast)
    ));
    float edge_weight = (1.0 - img_weight) * edge_response;

    // 3. Flat background layer with bilateral halo-guarded 13-tap Gaussian/disc blur
    float bg_weight = saturate(1.0 - img_weight - edge_weight);

    float2 step_uv = clamp(blur_radius, 0.0, 60.0) * 0.15 * texel_size;
    float3 blurred_rgb = rgb;
    if (blur_radius > 0.05 && bg_weight > 0.001)
    {
        static const float2 TAP_OFFSETS[12] = {
            float2(-1.0,  0.0), float2( 1.0,  0.0),
            float2( 0.0, -1.0), float2( 0.0,  1.0),
            float2(-1.06, -1.06), float2( 1.06, -1.06),
            float2(-1.06,  1.06), float2( 1.06,  1.06),
            float2(-2.0,  0.0), float2( 2.0,  0.0),
            float2( 0.0, -2.0), float2( 0.0,  2.0)
        };
        static const float TAP_WEIGHTS[12] = {
            0.11, 0.11, 0.11, 0.11,
            0.06, 0.06, 0.06, 0.06,
            0.025, 0.025, 0.025, 0.025
        };

        float3 acc_rgb = rgb * 0.22;
        float acc_w = 0.22;

        [unroll]
        for (int i = 0; i < 12; ++i)
        {
            float3 tap_c = sample_source_rgb(input.uv + TAP_OFFSETS[i] * step_uv);
            float dl = abs(compute_luminance(tap_c) - l11);
            float flat_guard = 1.0 - smoothstep(0.10, 0.28, dl);
            float w = TAP_WEIGHTS[i] * flat_guard;
            acc_rgb += tap_c * w;
            acc_w += w;
        }
        blurred_rgb = saturate(acc_rgb / max(acc_w, 0.001));
    }

    float out_alpha = clamp(
        img_weight * image_opacity + edge_weight * text_opacity + bg_weight * bg_opacity,
        0.02,
        1.0
    );
    float3 out_rgb = saturate(
        img_weight * rgb + edge_weight * rgb + bg_weight * blurred_rgb
    );

    return float4(out_rgb * out_alpha, out_alpha);
}
