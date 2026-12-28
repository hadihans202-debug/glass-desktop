// The wallpaper scenes beside Velvet, the weather and the crossfade. One 96-byte buffer
// (`gpu.rs Uniform`), one full-screen triangle (`shader.hlsl vs`).
cbuffer Scene : register(b0) {
    float2 size; float t, amp;
    float night, sun, share, morning;
    float moon, light, scale, oled;
    float2 pointer, lean;
    float2 fit; float clockMode, solid;
    float wet, strength; float2 nudge;
};
Texture2D tex : register(t0);
Texture2D fillTex : register(t1);
Texture2D layers : register(t2);  // red: the subject, green: how near
Texture2D glyphs : register(t3);  // the clock, with mips
SamplerState samp : register(s0);
struct V { float4 pos : SV_POSITION; float2 uv : TEXCOORD0; };

// (not the sine hash: with small whole numbers it lines its dots up)
float hash(float2 p) {
    float3 q = frac(p.xyx * .1031);
    q += dot(q, q.yzx + 33.33);
    return frac((q.x + q.y) * q.z);
}
float noise(float2 p) {
    float2 i = floor(p), f = frac(p);
    f = f * f * (3. - 2. * f);
    return lerp(lerp(hash(i), hash(i + float2(1, 0)), f.x),
                lerp(hash(i + float2(0, 1)), hash(i + float2(1, 1)), f.x), f.y);
}
float3 finish(float3 c, float2 px) {
    float grain = frac(52.982 * frac(dot(px, float2(.06711056, .00583715)))) - .5;
    return saturate(c * light + grain / 255. * step(.004, max(c.r, max(c.g, c.b))));
}
// Stars that do not move with the sky; `px` in DIP.
float stars(float2 px, float density) {
    float2 cell = floor(px / 26.);
    float h = hash(cell);
    float2 at = (cell + .2 + .6 * float2(hash(cell + 7.), hash(cell + 13.))) * 26.;
    float twinkle = .75 + .25 * sin(t * (.4 + h) + h * 40.);
    return step(1. - density, h) * smoothstep(1.3, .2, length(px - at)) * twinkle;
}

// The picture as Windows' "Fill" shows it.
float4 ps_photo(V v) : SV_Target {
    return float4(tex.SampleLevel(samp, (v.uv - .5) * fit + .5, 0).rgb, 1.);
}

// Living sky: soft hills, the sun by day and the moon with its shape by night.
float4 ps_sky(V v) : SV_Target {
    float2 uv = v.uv;
    float aspect = size.x / size.y;
    float2 p = float2(uv.x * aspect, uv.y);
    float day = 1. - night;
    float glow = 4. * night * day;
    float3 top = lerp(float3(.20, .47, .80), float3(.004, .008, .026), night);
    float3 low = lerp(float3(.70, .83, .95), float3(.022, .032, .070), night);
    float3 warm = lerp(float3(1., .47, .20), float3(.96, .52, .62), morning);
    float3 c = lerp(top, low, smoothstep(0., .72, uv.y));
    c = lerp(c, warm, glow * smoothstep(.22, .74, uv.y) * .85);
    float up = step(share, 1.);
    float way = share - (1. - up);
    float2 body = float2((.08 + .84 * way) * aspect, .70 - .52 * sin(3.14159265 * way));
    float d = length(p - body);
    if (up > .5) {
        float3 disc = lerp(float3(1., .97, .88), warm, glow);
        c += disc * exp(-d * d * 60.) * .28;
        c = lerp(c, disc, smoothstep(.038, .034, d));
    } else {
        c += stars(uv * size / scale + nudge, .16) * smoothstep(.55, 1., night) * (1. - smoothstep(.55, .75, uv.y)) * .8;
        float2 q = (p - body) / .034;
        float r2 = dot(q, q);
        if (r2 < 1.) {
            // The lit side of a sphere seen from the front, at this day of the moon.
            float a = moon * 6.2831853;
            float lit = smoothstep(-.06, .06, q.x * sin(a) - sqrt(1. - r2) * cos(a));
            float mare = .86 + .14 * noise(q * 3.);
            c = lerp(c, lerp(float3(.03, .04, .07), float3(.78, .80, .84) * mare, lit), smoothstep(1., .86, r2));
        }
        c += float3(.10, .12, .18) * exp(-d * d * 90.) * (.5 - .5 * cos(moon * 6.2831853));
    }
    float far = .66 + .055 * sin(p.x * 2.3 + 1.) + .03 * sin(p.x * 5.1);
    float near = .80 + .06 * sin(p.x * 1.7 + 4.) + .025 * sin(p.x * 4.3 + 1.);
    float px = 1.5 / size.y;
    float3 hillFar = lerp(float3(.17, .32, .34), float3(.008, .014, .028), night) + warm * glow * .10;
    float3 hillNear = lerp(float3(.10, .22, .19), float3(.003, .006, .012), night) + warm * glow * .04;
    c = lerp(c, lerp(hillFar, low, .25 * day), smoothstep(far - px, far + px, uv.y));
    c = lerp(c, hillNear * (1.05 - .3 * uv.y), smoothstep(near - px, near + px, uv.y));
    return float4(finish(c, v.pos.xy), 1.);
}

// Green and violet curtains over a black mountain line.
float4 ps_aurora(V v) : SV_Target {
    float2 uv = v.uv;
    float aspect = size.x / size.y;
    float x = uv.x * aspect;
    float3 c = lerp(float3(.004, .010, .028), float3(.012, .028, .052), uv.y);
    c += stars(uv * size / scale + nudge, .10) * .45;
    for (int i = 0; i < 3; i++) {
        float k = (float)i;
        float wave = noise(float2(x * (1.4 + .5 * k) + t * .03 * (k + 1.), t * .02 + k * 9.));
        float base = .28 + .11 * k + .22 * (wave - .5) * (.4 + amp);
        float up = base - uv.y;
        float body = up > 0. ? exp(-up * (7. + 2. * k)) : exp(up * 34.);
        float ray = .55 + .45 * noise(float2(x * 22. + wave * 6. + t * .12 * (k - 1.), k * 3.));
        float patch = smoothstep(.15, .75, noise(float2(x * .9 - t * .015, k * 5.)));
        float3 green = float3(.10, .80, .45), violet = float3(.42, .22, .72);
        float3 hue = lerp(green, violet, smoothstep(.0, .22, up) + .18 * k);
        c += hue * body * ray * patch * (.72 - .14 * k) * (.55 + .45 * night);
    }
    float ridge = .80 + .10 * (noise(float2(x * 3., 4.)) - .5) + .05 * (noise(float2(x * 11., 8.)) - .5);
    c = lerp(c, float3(.001, .002, .004), smoothstep(ridge - .004, ridge + .004, uv.y));
    return float4(finish(c, v.pos.xy), 1.);
}

// Big soft colour clouds that flow together.
float4 ps_drift(V v) : SV_Target {
    float2 uv = v.uv;
    float aspect = size.x / size.y;
    float2 p = float2(uv.x * aspect, uv.y);
    float2 bent = p + .12 * float2(sin(p.y * 3.1 + t * .11), cos(p.x * 2.7 - t * .09));
    float3 dayInk[4] = { float3(.98, .56, .42), float3(.96, .76, .40), float3(.45, .66, .92), float3(.80, .52, .84) };
    float3 nightInk[4] = { float3(.05, .12, .34), float3(.03, .20, .30), float3(.14, .07, .30), float3(.02, .05, .16) };
    float3 sum = 0.;
    float weight = 0.;
    for (int i = 0; i < 4; i++) {
        float k = (float)i;
        float2 at = float2(aspect * (.5 + .42 * sin(t * (.031 + .007 * k) + k * 1.7)),
                           .5 + .40 * cos(t * (.027 + .005 * k) + k * 2.9));
        float2 d = bent - at;
        float w = exp(-dot(d, d) * 3.2) + .001;
        sum += lerp(dayInk[i], nightInk[i], night) * w;
        weight += w;
    }
    float3 c = sum / weight;
    c *= lerp(1., .75 + .25 * smoothstep(0., .9, weight), night);
    return float4(finish(c, v.pos.xy), 1.);
}

// Gentle waves to the horizon, with the path of the sun or moon on the water.
float4 ps_ocean(V v) : SV_Target {
    float2 uv = v.uv;
    float aspect = size.x / size.y;
    float horizon = .50;
    float glow = 4. * night * (1. - night);
    float up = step(share, 1.);
    float way = share - (1. - up);
    float2 body = float2(.08 + .84 * way, horizon - .06 - .34 * sin(3.14159265 * way));
    float3 top = lerp(float3(.24, .50, .80), float3(.004, .008, .022), night);
    float3 low = lerp(float3(.74, .85, .94), float3(.030, .044, .086), night);
    float3 warm = lerp(float3(1., .50, .24), float3(.95, .55, .62), morning);
    float3 lamp = up > .5 ? lerp(float3(1., .96, .86), warm, glow) : float3(.62, .68, .80);
    float3 c;
    if (uv.y < horizon) {
        c = lerp(top, low, uv.y / horizon);
        c = lerp(c, warm, glow * smoothstep(.15, horizon, uv.y) * .8);
        float2 d = (uv - body) * float2(aspect, 1.);
        c += lamp * exp(-dot(d, d) * 90.) * (up > .5 ? .30 : .12);
        c = lerp(c, lamp, smoothstep(.030, .026, length(d)));
    } else {
        float depth = uv.y - horizon;
        float z = .06 / (depth + .012);
        float x = (uv.x - .5) * aspect * z * 7.;
        float speed = t * (.35 + amp);
        float wave = sin(z * 9. + speed) * .5 + sin(x * 1.7 + z * 4.3 - speed * .8) * .3
                   + noise(float2(x * 2.2 + speed * .2, z * 6. - speed * .35)) - .5;
        float near = saturate(depth / (1. - horizon));
        float3 water = lerp(lerp(low, warm, glow * .5) * .62, top * .34, sqrt(near));
        c = water * (1. + night * .8) * (1. + .20 * wave * saturate(depth * 8.));
        float spread = .025 + .16 * depth;
        float path = exp(-pow((uv.x - body.x) * aspect / spread, 2.));
        c += lamp * path * (.08 + smoothstep(-.15, .5, wave)) * (up > .5 ? .5 : .28);
    }
    return float4(finish(c, v.pos.xy), 1.);
}

// Warm lights over a dark meadow after sunset; by day a green field with floating seeds.
float4 ps_fireflies(V v) : SV_Target {
    float2 uv = v.uv;
    float2 dip = uv * size / scale;
    float2 whole = size / scale;
    float day = 1. - night;
    float aspect = size.x / size.y;
    float3 c = lerp(lerp(float3(.58, .74, .86), float3(.42, .58, .30), smoothstep(.30, .70, uv.y)),
                    lerp(float3(.008, .014, .034), float3(.004, .012, .010), smoothstep(.35, .75, uv.y)), night);
    float x = uv.x * aspect;
    float blade = .84 + .07 * noise(float2(x * 40., 1.)) + .05 * sin(x * 2.1) - .03 * noise(float2(x * 9., 3.));
    float3 grass = lerp(float3(.20, .33, .14), float3(.001, .004, .003), night);
    c = lerp(c, grass, smoothstep(blade - .006, blade + .006, uv.y));
    float2 away = pointer;
    float lit = smoothstep(.35, .75, night);
    for (int i = 0; i < 60; i++) {
        float k = (float)i + 1.;
        float2 home = float2(hash(float2(k, 1.)), .42 + .52 * hash(float2(k, 2.)));
        float2 at = home * whole + float2(sin(t * (.21 + .17 * hash(float2(k, 3.))) + k * 2.), cos(t * (.17 + .13 * hash(float2(k, 4.))) + k)) * 34.;
        // By day the seeds float on across the field.
        at.x += day * t * (4. + 5. * hash(float2(k, 6.)));
        at.x = frac(at.x / whole.x) * whole.x;
        float2 from = at - away;
        float far = max(length(from), 1.);
        at += from / far * 46. * smoothstep(60., 0., far);
        float d = length(dip - at);
        if (night > .5) {
            float pulse = .55 + .45 * sin(t * (.7 + hash(float2(k, 5.))) + k * 5.);
            c += float3(1., .78, .30) * (exp(-d * d / 5.) * .9 + exp(-d * d / 90.) * .16) * pulse * lit;
        } else if (i < 36) {
            c = lerp(c, float3(1., 1., .97), exp(-d * d / 4.) * .7 * day);
        }
    }
    return float4(finish(c, v.pos.xy), 1.);
}

// The picture in layers: what is behind, the clock in it, and the subject in front.
float clockAt(float2 uv) { return glyphs.SampleLevel(samp, uv, 0).r; }
float3 clock_over(float3 back, float2 uv, float2 q) {
    // Liquid glass digits: what lies behind bends inside their edges, under a white body.
    float2 step2 = 4. / size;
    float a = clockAt(uv);
    float shade = glyphs.SampleLevel(samp, uv - float2(0., 3. * scale / size.y), 3.).r;
    float3 c = back * (1. - .45 * saturate(shade * 1.4) * (1. - a));
    if (a <= 0.) return c;
    float2 slope = float2(
        glyphs.SampleLevel(samp, uv + float2(step2.x, 0.), 2.).r - glyphs.SampleLevel(samp, uv - float2(step2.x, 0.), 2.).r,
        glyphs.SampleLevel(samp, uv + float2(0., step2.y), 2.).r - glyphs.SampleLevel(samp, uv - float2(0., step2.y), 2.).r);
    float3 bent = tex.SampleLevel(samp, q - slope * 26. * scale / size, 0).rgb;
    float rim = saturate(dot(slope, float2(-.7, -.7)) * 2.);
    float3 glass = lerp(bent, float3(1., 1., 1.), .66) + rim * .25;
    return lerp(c, solid > .5 ? float3(1., 1., 1.) : saturate(glass), a);
}
float4 ps_depth(V v) : SV_Target {
    float2 uv = v.uv;
    float reach = saturate(length(lean));
    // At rest exactly the Windows picture; while it moves 2 % larger, so no edge ever shows.
    float zoom = 1. / (1. + .02 * reach);
    float2 base = (uv - .5) * zoom + .5;
    float2 dip = scale / size;
    float near = layers.SampleLevel(samp, base, 0).g;
    // The far background goes 4 DIP against the pointer, the ground up to 5 DIP with it.
    float2 ub = base - lean * lerp(-4., 5., near) * dip;
    float2 us = base - lean * 10. * dip;
    // What lies behind the subject shows only as far as it has moved: at rest it is the photo.
    float hole = layers.SampleLevel(samp, ub, 0).r * saturate(reach * 8.);
    float2 qb = (ub - .5) * fit + .5;
    float3 c = tex.SampleLevel(samp, qb, 0).rgb;
    if (hole > 0.) c = lerp(c, fillTex.SampleLevel(samp, ub, 0).rgb, hole);
    if (clockMode > .5 && clockMode < 1.5) c = clock_over(c, uv, qb);
    float m = layers.SampleLevel(samp, us, 0).r;
    if (m > 0.) c = lerp(c, tex.SampleLevel(samp, (us - .5) * fit + .5, 0).rgb, m);
    if (clockMode > 1.5) c = clock_over(c, uv, qb);
    return float4(c * light, 1.);
}

// Rain or snow on the wallpaper, from a hash of cell and time: no list and no memory.
float4 ps_wet(V v) : SV_Target {
    float2 dip = v.uv * size / scale;
    float a = 0.;
    bool snow = wet > 1.5;
    for (int layer = 0; layer < 3; layer++) {
        float k = (float)layer;
        if (snow) {
            float cell = 64. + 30. * k;
            float speed = 26. + 16. * k;
            float2 p = dip + float2(sin(t * .5 + dip.y * .012 + k * 2.) * 12. + t * 6., -t * speed);
            float2 id = floor(p / cell);
            float2 at = (id + .15 + .7 * float2(hash(id + k), hash(id + k + 17.))) * cell;
            float r = 1.3 + .9 * k;
            a += step(.35, hash(id + 41. * (k + 1.))) * smoothstep(r, r * .3, length(p - at)) * (.55 + .15 * k);
        } else {
            float2 cell = float2(34. + 12. * k, 150. + 40. * k);
            float speed = 620. + 180. * k;
            float2 p = float2(dip.x + dip.y * .07, dip.y - t * speed);
            float column = floor(p.x / cell.x);
            p.y += hash(float2(column, k)) * cell.y;
            float2 id = floor(p / cell);
            float2 f = p - id * cell;
            float x = (.15 + .7 * hash(id + k)) * cell.x;
            float tail = 16. + 10. * k;
            a += step(.45, hash(id + 29.)) * smoothstep(.9, .2, abs(f.x - x)) * smoothstep(0., tail, f.y) * step(f.y, tail) * (.16 + .08 * k);
        }
    }
    a = saturate(a) * strength;
    float3 ink = snow ? float3(.96, .98, 1.) : float3(.76, .84, .96);
    return float4(ink * a, a);
}

// The frame that was there, fading away over the new one.
float4 ps_fade(V v) : SV_Target {
    return float4(tex.SampleLevel(samp, v.uv, 0).rgb * strength, strength);
}
