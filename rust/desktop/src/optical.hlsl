// Wallpaper refraction and Glasswork rim models ported from glass-renderer.js.
// Glasswork rim, RGB split and tone model: Copyright (c) 2026 Kubai087, MIT.
// See THIRD-PARTY-NOTICES.md and licenses/glasswork-MIT.txt.
cbuffer GlassUniforms : register(b0) {
    float4 panel;            // monitor-relative center and half-size, physical px
    float4 geometry;         // radius, DPI scale, fixed shape, capsule contour
    float4 surface;          // material strength, opacity, readability, rim strength
    float4 sceneDomain;      // window origin relative to its monitor, inverse monitor size
    float4 imageTransform;   // monitor UV to wallpaper UV
    float4 imageBorder;      // desktop color and tiled flag
    float4 interaction;      // Astro, hover, press, seconds
    float4 pointer;          // exact monitor-local coordinates, spring lean
    float4 liquid;           // wave amplitude and direction, accent, style Astro scene flag
    float4 styleShape;       // bevel, refraction, IOR, dispersion
    float4 styleBody;        // blur, diffusion, saturation, grain
    float4 styleTint;        // RGB and base tint mix
    float4 styleLight;       // reflection, highlight, shadow
    float4 styleTone;        // brightness, contrast, edge, power
    float4 styleVeil;        // material opacity, contrast adaptation, density, min tint
    float4 styleExtra;       // max tint, Glasswork, classic, adaptive pearl
    float4 dynamicRect;      // monitor-relative origin and inverse captured extent
    float4 windowRect;       // monitor-relative origin and inverse captured extent
    float4 treatment;        // theme text, selection, composite over scene, display DPI / 96
}

Texture2D wallpaper : register(t0);
Texture2D dynamicWallpaper : register(t1);
Texture2D foregroundWindow : register(t2);
SamplerState linearClamp : register(s0);
static const float3 luma = float3(.2126, .7152, .0722);
// First half of the 25 support planes in PrismCapsule. The other half is its mirror.
static const float3 capsulePlanes[13] = {
    float3(1.000000000, 0.000000000, 1.000000000),
    float3(0.997858923, 0.065403129, 1.017571719),
    float3(0.991444861, 0.130526192, 1.040839841),
    float3(0.980785280, 0.195090322, 1.065013675),
    float3(0.965925826, 0.258819045, 1.088544595),
    float3(0.946930129, 0.321439465, 1.110558865),
    float3(0.923879533, 0.382683432, 1.130478665),
    float3(0.896872742, 0.442288690, 1.147892468),
    float3(0.866025404, 0.500000000, 1.162497175),
    float3(0.831469612, 0.555570233, 1.174068268),
    float3(0.793353340, 0.608761429, 1.182443047),
    float3(0.751839807, 0.659345815, 1.187510807),
    float3(0.707106781, 0.707106781, 1.189207115),
};

float hash2(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float2 monitorUv(float2 at) {
    return saturate(at * sceneDomain.zw);
}

float3 wallpaperAt(float2 uv, float level) {
    float2 mapped = uv * imageTransform.xy + imageTransform.zw;
    if (imageBorder.w > .5) {
        mapped = frac(mapped);
    } else if (any(mapped < 0) || any(mapped > 1)) {
        return imageBorder.rgb;
    }
    return wallpaper.SampleLevel(linearClamp, mapped, level).rgb;
}

float3 rawWallpaper(float2 uv) {
    return wallpaperAt(uv, 0);
}

float3 layer(float3 below, Texture2D image, float4 area, float2 at, float level) {
    if (area.z <= 0) return below;
    float2 uv = (at - area.xy) * area.zw;
    if (any(uv < 0) || any(uv > 1)) return below;
    float4 pixel = image.SampleLevel(linearClamp, uv, level);
    // Match composeScene's ONE / ONE_MINUS_SRC_ALPHA blend for captured BGRA.
    return pixel.rgb + below * (1 - pixel.a);
}

float3 sceneAt(float2 at, float level) {
    float2 p = monitorUv(at);
    float3 color = wallpaperAt(p, level);
    if (liquid.w > .5) {
        float light = exp(-length((p - float2(.65, .84)) * float2(1, 2)) * 3);
        float gray = dot(color, luma);
        color = lerp(gray.xxx, color, .74);
        color = lerp(color, float3(.095, .105, .13), .22) + float3(.025, .035, .06) * light;

        float2 q = p / (sceneDomain.zw * geometry.y) / 60;
        float2 cell = floor(q);
        float seed = hash2(cell);
        float2 star = float2(hash2(cell + 2), hash2(cell + 7)) * .8 + .1;
        float2 st = (frac(q) - star) * 60;
        float core = exp(-dot(st, st) / lerp(.45, 1.5, step(.96, seed)));
        float glow = exp(-dot(st, st) / 12) * .09;
        float rays = (exp(-abs(st.x) * 3 - abs(st.y) * .65)
            + exp(-abs(st.y) * 3 - abs(st.x) * .65)) * .14 * step(.985, seed);
        float3 starColor = lerp(float3(.68, .84, 1), float3(1, .96, .82), step(.92, seed));
        color += (core + glow + rays) * step(.78, seed) * starColor * lerp(.65, 1.15, step(.96, seed));
    }
    color = layer(color, dynamicWallpaper, dynamicRect, at, level);
    color = layer(color, foregroundWindow, windowRect, at, level);
    return color;
}

float3 sampleScene(float2 at) {
    return sceneAt(at, 0);
}

float3 separated(float2 red, float2 green, float2 blue) {
    return float3(sampleScene(red).r, sampleScene(green).g, sampleScene(blue).b);
}

float signedDistance(float2 p, float2 halfSize, float radius) {
    float r = clamp(radius, 0, min(halfSize.x, halfSize.y));
    float2 q = abs(p) - halfSize + r;
    if (geometry.w > .5) {
        q = float2(max(q.x, q.y), min(q.x, q.y));
        float d = q.x - r;
        [unroll] for (uint i = 1; i < 13; ++i) {
            d = max(d, dot(q, capsulePlanes[i].xy) - r * capsulePlanes[i].z);
        }
        return d;
    }
    return length(max(q, 0)) + min(max(q.x, q.y), 0) - r;
}

float fluidProfile(float x) {
    float a = min(abs(x), 1);
    float middle = exp(-a * a * 6);
    float shoulder = (a - .55) * 3;
    float shoulders = exp(-shoulder * shoulder);
    return lerp(.8 * shoulders - .25 * middle, .9 * middle - .3 * pow(a, 1.4), (liquid.y + 1) * .5);
}

float3 softSample(float2 p, float radius) {
    float2 horizontal = float2(radius, 0);
    float2 vertical = float2(0, radius);
    float2 downRight = horizontal + vertical;
    float2 upRight = horizontal - vertical;
    return (sampleScene(p) * 4
        + 2 * (sampleScene(p + horizontal) + sampleScene(p - horizontal)
             + sampleScene(p + vertical) + sampleScene(p - vertical))
        + sampleScene(p + downRight) + sampleScene(p - downRight)
        + sampleScene(p + upRight) + sampleScene(p - upRight)) / 16;
}

float2 refracted(float3 normal, float ior, float opticalPath) {
    float3 ray = refract(float3(0, 0, -1), normal, 1 / ior);
    return ray.xy / max(-ray.z, .3) * opticalPath;
}

float gaussian(float x) {
    return exp(-x * x);
}

float edgeLight(float2 gradient, float2 normalizedPointer, float hover, float tracking, float power) {
    return pow(max(dot(gradient, normalize(float2(-.65, -.85) + normalizedPointer * hover * tracking)), 0), power);
}

float3 configurable(float2 p, float2 d, float2 grad, float depth, float2 normalPointer, float hover, float press) {
    float scale = geometry.y;
    bool glasswork = styleExtra.y > .5;
    bool pearl = styleExtra.w > .5;
    float bevel = min(styleShape.x * scale, max(2 * scale, min(panel.z, panel.w) * (glasswork ? 2 / 3.5 : .76)));
    if (pearl) bevel = min(bevel, max(5 * scale, min(.72 * min(panel.z, panel.w), .60 * geometry.x)));
    float t = saturate(depth / bevel);
    float arc = sqrt(max(1 - (1 - t) * (1 - t), 0));
    float edge = 1 - smoothstep(0, bevel, depth);
    float3 normal = normalize(float3(-grad * .74 * (1 - t) / max(arc, .17), 1));
    // Keep the body registered. Local curvature around the pointer changes
    // the direction and length of the ray only within the bevel.
    float crest = 0;
    if (pearl) {
        float2 relative = (p - pointer.xy) / max(40 * scale, min(panel.z, panel.w) * 1.2);
        crest = hover * edge * exp(-3 * dot(relative, relative));
        normal = normalize(normal + float3(relative * (.70 * crest), 0));
    }
    float2 drift = pointer.zw * edge * edge * hover * 1.4 * scale;
    float2 red;
    float2 green;
    float2 blue;
    if (glasswork) {
        float amount = styleTone.z * bevel * pow(1 - t, styleTone.w) * styleShape.y * (styleShape.z - 1) / .46;
        float2 inward = -grad * amount * (1 + hover * .10 - press * .12);
        red = p + inward * (1 + styleShape.w) + drift;
        green = p + inward + drift;
        blue = p + inward * (1 - styleShape.w) + drift;
    } else {
        float path = bevel * (.72 + 1.18 * arc) * styleShape.y * (1 + hover * .10 - press * .12)
            * styleTone.z * pow(max(1 - t, .001), styleTone.w / 2.6 - 1);
        path *= 1 + .12 * crest;
        red = p + refracted(normal, max(1.05, styleShape.z - styleShape.w), path) + drift;
        green = p + refracted(normal, styleShape.z, path) + drift;
        blue = p + refracted(normal, styleShape.z + styleShape.w, path) + drift;
    }
    float3 c = separated(red, green, blue);
    if (styleBody.x > .01 && styleBody.y > .001) {
        if (glasswork) {
            float2 horizontal = float2(styleBody.x * scale, 0);
            float2 vertical = horizontal.yx;
            float3 soft = (c * 4 + 2 * (
                separated(red + horizontal, green + horizontal, blue + horizontal)
                + separated(red - horizontal, green - horizontal, blue - horizontal)
                + separated(red + vertical, green + vertical, blue + vertical)
                + separated(red - vertical, green - vertical, blue - vertical))) / 12;
            c = lerp(c, soft, styleBody.y);
        } else {
            float3 soft = softSample(green, styleBody.x * scale * lerp(1, .22, edge));
            c = lerp(c, soft, styleBody.y * lerp(1, .25, edge));
        }
    }
    float luminance = dot(c, luma);
    c = lerp(luminance.xxx, c, styleBody.z);
    c = ((c - .5) * styleTone.y + .5) * styleTone.x;
    float tint = styleTint.a;
    if (styleVeil.z > .001) {
        float target = .5;
        if (styleVeil.y > .001) {
            float2 span = float2(12, 8) * scale;
            float middle = dot(sampleScene(p), luma);
            float a = dot(sampleScene(p + span), luma);
            float b = dot(sampleScene(p - span), luma);
            float activity = saturate(abs(a - b) * 2.4 + abs(middle - (a + b) * .5) * 1.3 + (1 - middle) * .12);
            target = lerp(.5, activity, styleVeil.y);
            if (pearl) target = lerp(.5, 1 - smoothstep(0, .4, luminance), styleVeil.y);
        }
        tint += lerp(styleVeil.w, styleExtra.x, target) * styleVeil.z;
    }
    c = lerp(c, styleTint.rgb, saturate(tint));
    float fresnel = .04 + .96 * pow(1 - normal.z, 5);
    float3 reflected = sampleScene(p + grad * bevel * 1.6);
    c = lerp(c, reflected, fresnel * styleLight.x * edge);
    float key = edgeLight(grad, normalPointer, hover, pearl ? .4 : .16, 3);
    float fineRim = gaussian((depth / scale - .65) / .65);
    c += max(0, 1 - c) * fineRim * styleLight.y * (.15 + .85 * key);
    c -= edge * edge * (1 - key) * styleLight.z * .11;
    c *= 1 - press * edge * .025;
    if (styleBody.w > .001) c += (hash2(floor(d + panel.xy)) - .5) * styleBody.w * (1 - edge * .8);
    return saturate(c);
}

float3 classic(float2 p, float2 d, float2 grad, float depth, float2 toPointer, float2 normalPointer, float focus) {
    float scale = geometry.y;
    float astro = interaction.x;
    float hover = interaction.y;
    float bevel = min(30 * scale, max(10 * scale, panel.w * .46));
    float rim = exp(-depth / bevel);
    float t = saturate(depth / bevel);
    float arc = sqrt(max(1 - (1 - t) * (1 - t), 0));
    float slope = .72 * (1 - t) / max(arc, .16);
    float3 normal = normalize(float3(-grad * slope, 1));
    float path = bevel * (.8 + 1.15 * arc) * (1 + hover * .16);
    float2 drift = d * .008 + (pointer.zw * 12 * scale + toPointer * focus * hover * .12) * rim * rim;
    float bend = lerp(.78, 1, surface.w);
    float2 red = p + (refracted(normal, 1.46 - .065, path) + drift) * bend;
    float2 green = p + (refracted(normal, 1.46, path) + drift) * bend;
    float2 blue = p + (refracted(normal, 1.46 + .065, path) + drift) * bend;
    float3 c = separated(red, green, blue);
    c = lerp(c, softSample(green, lerp(2.2, .65, rim) * scale), lerp(.5, .18, rim));
    float luminance = dot(c, luma);
    c = lerp(luminance.xxx, c, lerp(1.16, .86, astro));
    float bright = smoothstep(.35, .88, luminance);
    float dark = 1 - smoothstep(.04, .3, luminance);
    float3 ambient = rawWallpaper(monitorUv(panel.xy));
    float chroma = max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
    c = lerp(c, ambient * luminance / max(dot(ambient, luma), .12), (1 - smoothstep(.05, .22, chroma)) * .08);
    c *= lerp(1, lerp(.86, .94, astro), bright);
    c += float3(.012, .018, .027) * dark;
    float fresnel = .04 + .96 * pow(1 - normal.z, 5);
    float3 reflection = sampleScene(p + grad * bevel * 2);
    c = lerp(c, reflection * .65 + float3(.28, .32, .36), fresnel * .38 * rim);

    float light = edgeLight(grad, normalPointer, hover, .25, 4);
    float specular = pow(max(dot(normal, normalize(float3(.4, .6, 1))), 0), 32);
    c += gaussian((depth / scale - .9) / .48) * (.10 + .44 * light) * (1 - bright * .35)
        * lerp(.5, 1, surface.w) + specular * rim * .16;
    c += rim * hover * .07;
    c -= rim * (1 - light) * .045;
    return c;
}

float3 aurora(float2 d, float hover) {
    if (interaction.x < .5 || hover < .003) return 0;
    float2 a = (d + panel.zw) / (panel.zw * 2);
    float time = interaction.w;
    float wave = .57 + sin(a.x * 5.5 + time * .38 + pointer.z * .6) * .16 + sin(a.x * 12 - time * .28) * .055;
    float above = wave - a.y;
    float curtain = exp(-max(above, 0) * 6) * smoothstep(-.035, .015, above);
    float filaments = .38 + .62 * pow(.5 + .5 * sin(a.x * 73 + sin(a.x * 16 - time * .6) * 3 + time * .4), 2);
    float hem = gaussian(above * 38);
    float veil = (curtain * filaments * .34 + hem * .28) * (.65 + .35 * sin(a.x * 3 + time * .25));
    float3 accent = liquid.z < .5 ? float3(.10, .85, .49) : float3(.95, .13, .28);
    float3 light = accent * veil;
    [unroll] for (uint index = 0; index < 5; ++index) {
        float period = 1.3 + float(index) * .34;
        float clock = time + float(index) * .29;
        float age = fmod(clock, period);
        float cycle = floor(clock / period);
        float seed = hash2(float2(index, cycle));
        float angle = .15 + seed * .48;
        float2 direction = float2(cos(angle), sin(angle));
        float scale = geometry.y;
        float2 origin = -panel.zw + float2(seed * panel.z * 1.5 - 30 * scale,
            hash2(float2(cycle, index + 4)) * panel.w * 1.4 - 12 * scale);
        float2 rel = (d - origin) / scale - age * (190 + 300 * seed) * direction;
        float trail = dot(-rel, direction);
        float crossing = dot(rel, float2(-direction.y, direction.x));
        float streak = exp(-crossing * crossing / 2) * smoothstep(0, 4, trail)
            * (1 - smoothstep(10, 55 + 80 * seed, trail));
        float spark = exp(-dot(rel, rel) / 4.5);
        float fade = saturate(age * 8) * saturate((period - age) * 3);
        light += (streak * .72 + spark) * fade * float3(.66, .87, 1);
    }
    return hover * light;
}

// Preserve contrast in the sampled scene: a dark patch and a bright patch
// should remain distinguishable even under the same text. Match the workspace
// WebGL pass, with just one coverage mask for lens, tint and moving outline.
float3 underText(float3 c) {
    c = saturate(c);
    float y = dot(c, luma);
    if (interaction.x > .5) {
        float wash = clamp((y - (.16 + .225 * y)) / max(y - .073, .01), .065, .72);
        return lerp(c, float3(.04, .074, .13), wash);
    }
    float lift = clamp((.65 + .255 * y - y) / max(.98 - y, .01), .055, .74);
    return lerp(c, float3(.953, .975, 1), lift);
}

float4 lensPixel(float4 position : SV_Position) : SV_Target {
    float2 p = position.xy + sceneDomain.xy;
    float scale = geometry.y;
    float hover = interaction.y;
    float press = interaction.z;
    float shapeMotion = 1 - geometry.z;
    float motionScale = min(1, panel.w / (70 * scale)) * shapeMotion;
    float2 d = p - panel.xy - pointer.zw * float2(5, 4) * scale * hover * motionScale;
    d /= float2(1 - (hover * .045 + press * .025) * shapeMotion, 1 + (hover * .035 - press * .065) * shapeMotion);
    d.x += sin(d.y / max(panel.w, 1) * 1.5) * pointer.z * 15 * scale * motionScale;
    d.y += sin(d.x / max(panel.z, 1) * 1.4) * pointer.w * 11 * scale * motionScale;
    if (abs(liquid.x) > .001) d.y = (d.y - liquid.x) / (1 + liquid.x / max(panel.w, 1) * fluidProfile(d.x / max(panel.z, 1)));

    float2 halfSize = max(.01, panel.zw - 2 * scale + (hover * 1.5 - press * 2.5) * scale * shapeMotion);
    float distance = signedDistance(d, halfSize, geometry.x);
    if (distance >= .8) discard;
    float coverage = 1 - smoothstep(-.8, .8, distance);
    // WebGL workbench and its editor consume the scene before refraction.
    // Avoid a second lens pass when exporting that unfiltered sample.
    if (surface.x == 0 && surface.z == 0 && treatment.x == 0 && treatment.z == 0) {
        float3 raw = dynamicRect.z > 0 || windowRect.z > 0 ? sampleScene(p) : rawWallpaper(monitorUv(p));
        float amount = coverage * surface.y;
        return float4(saturate(raw) * amount, amount);
    }
    float e = .7 * scale;
    float2 dx = float2(e, 0);
    float2 dy = dx.yx;
    float2 grad = normalize(float2(
        signedDistance(d + dx, halfSize, geometry.x) - signedDistance(d - dx, halfSize, geometry.x),
        signedDistance(d + dy, halfSize, geometry.x) - signedDistance(d - dy, halfSize, geometry.x)) + .0001);
    float depth = max(-distance, 0);
    float2 normalPointer = clamp((pointer.xy - panel.xy) / max(panel.zw, 1), -1, 1);
    float2 toPointer = (p - pointer.xy) / scale;
    float focus = exp(-dot(toPointer, toPointer) / 4800);
    float3 original = dynamicRect.z > 0 || windowRect.z > 0 ? sampleScene(p) : rawWallpaper(monitorUv(p));
    float3 c = styleExtra.z > .5
        ? classic(p, d, grad, depth, toPointer * scale, normalPointer, focus)
        : configurable(p, d, grad, depth, normalPointer, hover, press);
    c += aurora(d, hover);
    c += focus * hover * (interaction.x > .5 ? .075 : .13);
    float following = exp(-dot(toPointer, toPointer) / 20000);
    float hue = saturate(.5 + (toPointer.x + .6 * toPointer.y) / 180);
    float3 flowingColor = lerp(float3(.12, .45, 1), float3(.10, .82, .58), smoothstep(0, .38, hue));
    flowingColor = lerp(flowingColor, float3(1, .78, .18), smoothstep(.38, .70, hue));
    flowingColor = lerp(flowingColor, float3(1, .22, .34), smoothstep(.70, 1, hue));
    float light = smoothstep(.58, .9, dot(original, luma));
    float depthDip = depth / scale;
    float edgeBand = gaussian((depthDip - 1.2) / .95);
    c += lerp(flowingColor, (flowingColor - 1) * .68, light)
        * following * hover * (edgeBand * .65 + exp(-depthDip / 4) * .09);

    float3 result = lerp(original, c, saturate(surface.x * styleVeil.x));
    if (treatment.x > .5 || surface.z > 0) {
        // Same rotated 3.5 DIP footprint as the workbench. Only the body
        // uses the softer levels. Refraction, cursor highlights and the
        // outer band retain the unfiltered scene and a single coverage edge.
        float dpi = max(.5, treatment.w);
        float2 a = float2(3.234, 1.339) * dpi;
        float2 b = float2(-a.y, a.x);
        float level = clamp(log2(2.3 * dpi), 0, 3);
        float3 soft = (sceneAt(p + a, level) + sceneAt(p - a, level)
                    + sceneAt(p + b, level) + sceneAt(p - b, level)) * .25;
        float spread = styleExtra.z > .5 ? .5 : styleBody.y;
        float weight = clamp(.62 - .28 * spread, .32, .62)
            * saturate(surface.x * styleVeil.x) * smoothstep(0, 7, depth / dpi);
        result = lerp(result, soft, weight);
    }
    if (treatment.x > .5) {
        // Text starts inside the padding. Let the curved rim keep its own
        // reflections and colour separation, without adding another outline.
        float face = smoothstep(.1, 6., depth / max(.5, treatment.w));
        result = lerp(saturate(result), underText(result), .44 + .56 * face);
        if (treatment.y > .5) {
            float night = interaction.x;
            float3 accent = lerp(float3(.08, .39, .82), float3(.46, .70, 1), night);
            result = lerp(result, accent, lerp(.17, .23, night));
        }
    } else {
        result *= 1 - surface.z * smoothstep(.18, .64, dot(result, luma));
    }
    if (treatment.z > .5) {
        return float4(lerp(original, saturate(result), surface.y) * coverage, coverage);
    }
    float alpha = coverage * surface.y;
    return float4(saturate(result) * alpha, alpha);
}
