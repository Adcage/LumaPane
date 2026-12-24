// Single-pass composite eye-care pixel shader supporting stackable Layer 1A effects:
// Stage 1: SmartDark (image-preserving dark inversion + 16x16 native-dark auto-exemption)
// Stage 2: Monochrome (E-Ink perceptual grayscale + contrast curve)
// Stage 3: PaperTint (warm paper / sage / amber tint for light or dark base)
// Stage 4: Dimmer (smooth luminance attenuation with dark-floor protection)

cbuffer WindowEffectsConstants : register(b0)
{
    float2 texel_size;
    float smart_dark;
    float monochrome;
    float paper_tint;
    float dimmer;
    float preserve_images;
    float native_dark_exempt;
    float paper_warmth;
    float paper_dim_white;
    float paper_soft_contrast;
    float eink_contrast;
    float3 paper_rgb_tint;
    float dimmer_level;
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

float3 apply_smart_dark(float3 rgb, float2 uv)
{
    float luma = compute_luminance(rgb);
    float sat = compute_saturation(rgb);

    float sat_sum = 0.0;
    [unroll]
    for (int dy = -1; dy <= 1; ++dy)
    {
        [unroll]
        for (int dx = -1; dx <= 1; ++dx)
        {
            float2 n_uv = uv + float2((float)dx, (float)dy) * texel_size;
            sat_sum += compute_saturation(sample_source_rgb(n_uv));
        }
    }
    float sat_avg = sat_sum * (1.0 / 9.0);

    float image_mask = 0.0;
    if (preserve_images >= 0.5)
    {
        image_mask = saturate(max(
            smoothstep(0.22, 0.42, sat),
            smoothstep(0.18, 0.35, sat_avg)
        ));
    }

    // Smooth eye-care dark curve:
    // L = 1.0 (#FFFFFF) -> ~0.12 deep slate gray (#1E1E22)
    // L <= 0.07 (#111111) -> ~0.87..0.92 crisp warm off-white
    float inv = saturate(1.0 - luma);
    float inv_curve = (inv <= 0.0001) ? 0.0 : pow(inv, 1.05);
    float3 slate_dark = float3(0.118, 0.118, 0.133);
    float3 warm_light = float3(0.925, 0.918, 0.902);
    float3 base_ui = lerp(slate_dark, warm_light, inv_curve);

    // Preserve subtle low-saturation UI tint differences smoothly.
    float3 chroma_delta = rgb - float3(luma, luma, luma);
    float3 inverted_ui_rgb = saturate(base_ui + chroma_delta * 0.65);

    return saturate(lerp(inverted_ui_rgb, rgb, image_mask));
}

float4 ps_main(VsOut input) : SV_Target
{
    float3 rgb = sample_source_rgb(input.uv);

    // Stage 1: SmartDark (skipped automatically when native-dark probe exempts the window)
    if (smart_dark >= 0.5 && native_dark_exempt < 0.5)
    {
        rgb = apply_smart_dark(rgb, input.uv);
    }

    // Stage 2: Monochrome E-Ink grayscale + contrast curve around 0.5
    if (monochrome >= 0.5)
    {
        float mono_luma = compute_luminance(rgb);
        float linear_contrast = (mono_luma - 0.5) * eink_contrast + 0.5;
        float s_curve = mono_luma * mono_luma * (3.0 - 2.0 * mono_luma);
        float s_contrast = (s_curve - 0.5) * eink_contrast + 0.5;
        float curve_weight = saturate((eink_contrast - 1.0) * 1.25) * 0.35;
        float mono_out = saturate(lerp(linear_contrast, s_contrast, curve_weight));
        rgb = float3(mono_out, mono_out, mono_out);
    }

    // Stage 3: PaperTint (warm paper on light base, warm amber highlights on dark base)
    if (paper_tint >= 0.5)
    {
        float cur_luma = compute_luminance(rgb);
        if (smart_dark >= 0.5)
        {
            float hi_mask = smoothstep(0.22, 0.85, cur_luma);
            float3 amber_target = lerp(
                float3(1.0, 0.92, 0.78),
                float3(1.0, 0.80, 0.54),
                saturate(paper_warmth)
            );
            float3 warm_hi = rgb * lerp(
                float3(1.0, 1.0, 1.0),
                amber_target,
                0.55 + 0.45 * saturate(paper_warmth)
            );
            rgb = saturate(lerp(rgb, warm_hi, hi_mask));
        }
        else
        {
            float white_suppression = 1.0 - paper_dim_white * 0.38 * smoothstep(0.18, 1.0, cur_luma);
            rgb *= white_suppression;
            rgb = lerp(rgb, float3(0.48, 0.46, 0.43), paper_soft_contrast * 0.30);
            rgb = saturate(rgb * paper_rgb_tint);
        }
    }

    // Stage 4: Dimmer with dark-floor protection
    if (dimmer >= 0.5)
    {
        float dim_scale = saturate(1.0 - dimmer_level * 0.68);
        float3 dark_floor = min(rgb, float3(0.035, 0.035, 0.035));
        rgb = saturate(max(rgb * dim_scale, dark_floor));
    }

    return float4(rgb, 1.0);
}
