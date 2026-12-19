cbuffer Scene : register(b0) {
    float4 frame;   // pixel width, pixel height, night theme, reveal
    float4 lens;    // optical center and axes in viewport-height units
    float4 motion;  // roll, generate fixture wallpaper, glint strength, wallpaper mapping mode
    float4 glint;   // traveling highlight in viewport-height units
    float4 imageTransform;
    float4 imageBorder;
};
Texture2D fixture : register(t0);
Texture2D wallpaper : register(t1);
SamplerState linearClamp : register(s0);

float4 vertex(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float bell(float x, float width) {
    float t = x / width;
    return exp(-t * t);
}

float random(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float valueNoise(float2 p) {
    float2 cell = floor(p), t = frac(p);
    t = t * t * (3 - 2 * t);
    return lerp(lerp(random(cell), random(cell + float2(1, 0)), t.x),
                lerp(random(cell + float2(0, 1)), random(cell + 1), t.x), t.y);
}

float stars(float2 uv, float2 size) {
    float2 sky = uv * size;
    float2 i = floor(sky);
    float seed = random(i);
    float2 p = frac(sky) - lerp(0.18, 0.82, float2(random(i + 42), random(i + 7)));
    return step(0.64, seed) * bell(length(p), 0.041 + 0.011 * seed) * seed;
}

float3 referenceWall(float2 uv, float night) {
    float y = saturate(uv.y);
    float sky = valueNoise(uv * float2(8, 4)) * 0.55 + valueNoise(uv * float2(20, 10)) * 0.3
        + valueNoise(uv * float2(50, 25)) * 0.15;
    float cloud = smoothstep(0.4, 0.83, sky) * bell(y - 0.47, 0.47);
    float3 daylight = lerp(float3(0.17, 0.36, 0.55), float3(0.69, 0.79, 0.85), y);
    daylight += cloud * float3(0.14, 0.18, 0.19);
    float3 starlight = lerp(float3(0.022, 0.039, 0.104), float3(0.115, 0.107, 0.223), y);
    starlight += cloud * float3(0.11, 0.09, 0.22);
    starlight += stars(uv, float2(90, 52)) * float3(0.83, 0.91, 1.0) * (1 - y * 0.73);

    // The straight rails make the refraction direction and final pixel alignment visible.
    float edge = min(abs(y - 0.54), abs(y - 0.61));
    float guide = bell(edge, 0.0013) * lerp(0.18, 0.14, night);
    float haze = max(0., y - 0.55);
    float slope = 0.73 + 0.085 * sin(uv.x * 6.6 + 2.1) + 0.035 * sin(uv.x * 13.2);
    float ridge = smoothstep(slope - 0.002, slope + 0.010, y);
    float3 terrain = lerp(float3(0.118, 0.222, 0.306), float3(0.027, 0.042, 0.105), night);
    return lerp(lerp(daylight, starlight, night) + guide, terrain, ridge * (0.58 + haze));
}

float3 revealedWall(float2 uv, float reveal) {
    float3 reference = fixture.SampleLevel(linearClamp, uv, 0).rgb;
    if (motion.w < 0.5 || reveal <= 0.) {
        return reference;
    }
    float2 image = uv * imageTransform.xy + imageTransform.zw;
    if (motion.w > 1.5) {
        image = frac(image);
    } else if (any(image < 0.) || any(image > 1.)) {
        return lerp(reference, imageBorder.rgb, reveal);
    }
    float4 backdrop = wallpaper.SampleLevel(linearClamp, image, 0);
    float3 opaque = lerp(imageBorder.rgb, backdrop.rgb, backdrop.a);
    return lerp(reference, opaque, reveal);
}

float4 pixel(float4 position : SV_Position) : SV_Target {
    float2 uv = position.xy / frame.xy;
    float night = frame.z, reveal = frame.w;
    if (motion.y > 0.5) {
        return float4(referenceWall(uv, night), 1);
    }
    float3 clean = revealedWall(uv, 1.);
    if (reveal >= 1) {
        return float4(clean, 1);
    }

    float aspect = frame.x / frame.y;
    float2 p = (uv - 0.5) * float2(aspect, 1);
    float s = sin(motion.x), c = cos(motion.x);
    float2 offset = p - lens.xy;
    float2 material = float2(c * offset.x + s * offset.y, -s * offset.x + c * offset.y);
    float2 oval = material / lens.zw;
    float r = length(oval);
    float2 gradient = oval / lens.zw;
    float2 normal = normalize(float2(c * gradient.x - s * gradient.y, s * gradient.x + c * gradient.y) + 0.00001);
    float distance = (r - 1) / max(0.1, length(gradient) / max(0.05, r));
    float pixelSize = 1.0 / frame.y;
    float face = 1 - smoothstep(-pixelSize, pixelSize, distance);

    float3 air = lerp(float3(0.070, 0.127, 0.208), float3(0.013, 0.023, 0.062), night);
    float bloom = bell(length((uv - float2(0.55, 0.25)) * float2(0.83, 1.1)), 0.59);
    air += bloom * lerp(float3(0.125, 0.207, 0.286), float3(0.053, 0.089, 0.181), night);
    air += stars(uv, float2(72, 42)) * night * 0.48;
    air += bell(uv.y - 0.51 + 0.17 * uv.x, 0.17) * float3(0.025, 0.044, 0.072);
    float3 background = lerp(air, clean, smoothstep(0.015, 0.93, reveal));

    if (r < 1.21) {
        float edge = bell(r - 0.975, 0.105);
        float strength = 1 - smoothstep(0.0, 0.96, reveal);
        float2 refraction = normal / float2(aspect, 1) * strength;
        float2 bent = uv - refraction * (0.028 + 0.055 * edge) * (0.45 + 0.55 * r);
        float shift = 0.012 * bell(r - 0.947, 0.042) * saturate(-normal.y)
            * bell(uv.x + 0.25 * uv.y - 0.61, 0.22);
        float3 transmitted = revealedWall(bent, reveal);
        transmitted.r = revealedWall(bent + refraction * shift, reveal).r;
        transmitted.b = revealedWall(bent - refraction * shift, reveal).b;
        float transmit = lerp(0.25 + 0.4 * edge, 1., reveal);
        float3 glass = lerp(background * float3(0.81, 0.99, 1.18), transmitted, transmit);
        float3 ice = float3(0.33, 0.69, 1.0);
        float3 violet = float3(0.57, 0.42, 1.0);
        float light = saturate(dot(normal, normalize(float2(-0.44, -0.89))));
        float whiteBand = bell(uv.x + 0.20 * uv.y - 0.44, 0.19);
        float key = lerp(0.055, 0.67, pow(light, 4)) * (0.27 + 0.73 * whiteBand);
        float3 dispersion = lerp(ice, violet, smoothstep(-0.87, 0.81, oval.x));
        float bevel = bell(r - 0.953, 0.028) * (0.09 + 0.38 * light);
        float caustic = bell(r - 0.807 + 0.056 * oval.x, 0.072) * (0.12 + 0.51 * light);
        float sheen = bell(oval.x + 0.76 * oval.y + 0.22, 0.45) * (1 - saturate(r)) * 0.31;
        glass += strength * (bevel * dispersion + caustic * dispersion * 0.42 + sheen * ice);
        glass -= strength * bell(r - 0.924, 0.014) * (0.044 + 0.084 * light);
        background = lerp(background, glass, face * strength);
        background += strength * (
            bell(distance + pixelSize, 0.0019 + pixelSize) * key * float3(1, 0.978, 0.918)
            + bell(distance, 0.017) * (0.025 + 0.095 * key) * dispersion
            + bell(distance + 0.009, 0.0031) * lerp(0.045, 0.18, pow(light, 3)) * dispersion);
    }
    float shade = smoothstep(0.37, 0.88, uv.y) * (1 - reveal) * 0.76;
    background *= 1 - shade;
    float distanceToPen = length(p - glint.xy);
    background += float3(0.95, 0.88, 0.71) * motion.z
        * (bell(distanceToPen, 0.006) * 0.86 + bell(distanceToPen, 0.023) * 0.29);
    return float4(saturate(background), 1);
}
