// ModePicker Studio: a continuous elliptical ribbon. The index buffer
// addresses 225 rings of 49 vertices. Both seams duplicate their UVs.
cbuffer Frame : register(b0) {
    float4 plans; // Work, Gaming, Gaming on battery, Silent
    float4 power; // Max battery, Turbo, Low power charging, seconds
    float4 tint;  // RGB, light theme
};

float2 rot(float2 p, float r) {
    float s, c;
    sincos(r, s, c);
    return p * c + float2(-p.y, p.x) * s;
}

float3 unit(float3 p, float3 fallback) {
    float n = dot(p, p);
    return n > 1e-12 ? p * rsqrt(max(n, 1e-12)) : fallback;
}

// The same material coordinates travel between plans. Uniform branches
// skip all inactive paths when the selection springs settle.
float3 path(float u) {
    float t = power.w * .43;
    float v = u + .18 * sin(t);
    float s, c;
    sincos(v, s, c);
    float3 sum = 0;
    [branch] if (plans.x != 0) {
        float3 p = float3(1.38*s*(.83+.17*s*s), .64*sin(2*v), .55*c);
        p.xy += float2(.05*sin(3*v+t), .055*cos(3*v-t));
        p.xy *= 1+.048*cos(2*v+t);
        p.yz = rot(p.yz, .14*sin(t));
        p.xy = rot(p.xy, .08*sin(t)+.10);
        p.xz = rot(p.xz, .25*sin(t*.77));
        sum += plans.x * p;
    }
    [branch] if (plans.y != 0) {
        float k = .42+.04*sin(t);
        float3 p = float3(k*(s+2*sin(2*v)), k*(c-2*cos(2*v)), -.60*sin(3*v+.2*sin(t)));
        p.xy *= float2(1.11, .93)*(1+.11*cos(3*v+t));
        p.xz = rot(p.xz, .32*sin(t));
        p.yz = rot(p.yz, .36*cos(t*.86)+.18);
        p.xy = rot(p.xy, .21*sin(t*.62)+.5);
        sum += plans.y * p;
    }
    [branch] if (plans.z != 0) {
        // Rotate the crossover onto a diagonal, widening the two lobes.
        float3 p = float3(1.13*s, .94*sin(2*v), .52*c);
        p.xy = rot(p.xy, .8+.15*sin(t));
        p.yz = rot(p.yz, .24*cos(t));
        sum += plans.z * p;
    }
    [branch] if (plans.w != 0) {
        float3 p = float3(1.31*s, .53*c+.43*s*s-.19, .28*sin(2*v+t));
        p.xy = rot(p.xy, .31+.10*cos(t));
        sum += plans.w * p;
    }
    [branch] if (power.x != 0) {
        float3 p = float3(1.34*s, .8*c*(1-.57*s*s), .35*sin(2*v-t));
        p.xy = rot(p.xy, .72+.12*sin(t));
        sum += power.x * p;
    }
    [branch] if (power.y != 0) {
        float3 p = float3(1.08*s+.34*sin(2*v), 1.08*c-.34*cos(2*v), .41*sin(3*v-t));
        p.xy = rot(p.xy, t*.78);
        p.xz = rot(p.xz, .35*sin(t));
        sum += power.y * p;
    }
    [branch] if (power.z != 0) {
        // Twice around the axis, returning behind the front turn.
        float3 p = float3(.59*s+.8*sin(2*v), .84*cos(2*v), .57*c);
        p.xy = rot(p.xy, -.35+.2*cos(t));
        p.yz = rot(p.yz, .37+.1*sin(t));
        sum += power.z * p;
    }
    return sum;
}

float3 ribbon(float u, float2 q, float3 center, float3 tangent) {
    float t = power.w*.49;
    float3 axis = unit(tangent, float3(1,0,0));
    float3 a = unit(cross(axis,float3(.06,0,1)),float3(0,1,0));
    float twist = u+.30*sin(3*u+t)+.92*t+.45*power.y*sin(2*u-t);
    float width = .287+.05*cos(2*u-t)+.023*plans.y-.094*plans.w;
    float thickness = .137+.028*plans.y+.025*sin(3*u-t)-.04*plans.w;
    float2 h = rot(float2(width, thickness)*q, twist);
    return center+a*h.x+cross(axis,a)*h.y;
}

struct Vertex {
    float4 position : SV_POSITION;
    float3 p : TEXCOORD0;
    float3 n : TEXCOORD1;
    float2 uv : TEXCOORD2;
};

Vertex vs(uint id : SV_VertexID) {
    Vertex o;
    o.uv = float2(id/49, id%49) * (6.28318530718 / float2(224,48));
    float u = o.uv.x;
    float2 q;
    sincos(o.uv.y, q.y, q.x);
    float3 c = path(u), next = path(u+.004);
    float3 axis = next-path(u-.004);
    o.p = ribbon(u,q,c,axis);
    float3 du = ribbon(u+.004,q,next,path(u+.008)-c)-o.p;
    float3 dq = ribbon(u,rot(q,.004),c,axis)-o.p;
    o.n = unit(cross(du,dq),float3(0,0,1));
    float zoom = .485-.044*plans.y;
    o.position = float4(o.p.xy*zoom*(1+.095*o.p.z), .5-.12*o.p.z, 1);
    return o;
}

// Integrate narrow reflections over the pixel footprint at grazing angles.
float beam(float x,float w) {
    float footprint = fwidth(x);
    float attenuation = rcp(1.0 + w * footprint * footprint / 6.0);
    return sqrt(attenuation) * exp(-x*x*w*attenuation);
}

float4 ps(Vertex v) : SV_TARGET {
    float3 p = v.p, ink = tint.rgb;
    float2 uv = v.uv;
    float t = power.w;
    float3 n = unit(v.n,float3(0,0,1));
    if (n.z < 0) n = -n;
    float3 e = normalize(float3(-p.xy*.12,1)), r = reflect(-e,n);
    float y = r.y+.24*r.x+.085*sin(t*.5+2*p.x);
    float travel = sin(2*uv.x-t*.58+sin(uv.y)*.33);
    float light = .42*beam(y-.5,18)+.73*beam(y-.69,380)+.66*beam(y+.67,65);
    float spec = .6*beam(r.x+.52,180)+.32*beam(r.x-.55,55);
    float edge = pow(1-saturate(abs(dot(n,e))),3);
    float3 glass = lerp(ink,float3(.4,.82,1),.28+.25*travel);
    float3 pearl = lerp(float3(1,.79,.62),float3(.69,.92,1),.5+.5*sin(5*r.x+r.y));
    float3 col = glass*(.4+.17*p.z+.15*n.y+.16*travel)+.085*ink;
    col += glass*.33*beam(sin(2*uv.y+uv.x+.42*t),12);
    col += pearl*(light+spec*.64+edge*.66)+.6*float3(.96,.96,1)*beam(y+.24,1200);
    col += float3(.22,.16,.25)*beam(sin(3*uv.y),95)+float3(.56,.38,.8)*edge*edge;
    col += ink*(.17+.19*sin(3*uv.x-t*.57)) + float3(.09,.06,.1)*beam(y-.1,8);
    col = col/(1+.43*col)*1.23;
    return float4(pow(max(col,0),.93),1);
}
