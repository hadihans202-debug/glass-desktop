cbuffer Scene:register(b0){ float2 fit; float t,amp; float night,sun,blue,oled; float phase,morning,protection,light; }
Texture2D tex:register(t0);
Texture2D soft:register(t1);
SamplerState samp:register(s0);
struct V{float4 pos:SV_POSITION;float2 uv:TEXCOORD0;};
V vs(uint id:SV_VertexID){V v;v.uv=float2((id<<1)&2,id&2);v.pos=float4(v.uv*float2(2,-2)+float2(-1,1),0,1);return v;}
float4 ps(V v):SV_Target{
float2 uv=v.uv;
float2 q=(uv-.5)*fit+.5;
float x=q.x,y=q.y;
float upper=1.-smoothstep(.38,.62,y);
float lower=smoothstep(.57,.84,y);
float a=t*.19+5.*x-3.*y + .45*sin(.113*t+3.*x);
float b=t*.134-3.1*x+7.*y;
float w=amp*smoothstep(.08,.68,y);
q.y+=w*y*(1.-y)*(.065*lower*sin(.147*t+6.*x)+.065*upper*cos(.104*t-4.*x)+.037*(1.-lower)*sin(.21*t-5.*x));
q.y+=w*y*(1.-y)*(.096*sin(a)+.054*sin(b)+.022*sin(2.*a+b));
q.x+=w*x*(1.-x)*(.093*cos(b)+.061*sin(a*.75+4.*y));
// Uniform daylight path skips all moon lighting and the blurred mip pair.
// Keep the same moving UVs, full-resolution target, grain and OLED roll-off.
float3 rgb;
if(night==0.){
float3 col=tex.SampleLevel(samp,q,0).rgb;
float3 dusk=col*float3(.87,.58,.51)+float3(.095,.035,.085)+float3(.13,.065,.012)*x;
rgb=lerp(col,dusk,sun);
}else{
float blend=night*(1.-smoothstep(.53,.86,q.y));
float3 col;
if(blend==1.) col=soft.SampleLevel(samp,q,.6).rgb;
else{
col=tex.SampleLevel(samp,q,0).rgb;
if(blend>0.) col=lerp(col,soft.SampleLevel(samp,q,.6).rgb,blend);
}
float l=dot(col,float3(.24,.66,.1)),warm=smoothstep(.01,.47,col.r-col.b);
float fold=smoothstep(.28,.61,q.y);
float3 moon=float3(.012,.018,.037)+float3(.18,.23,.31)*pow(saturate(1.-l),1.8);
moon+=fold*float3(.21,.26,.36)*pow(saturate(l),7.);
moon+=float3(.035,.04,.075)*(1.-x);
float copper=warm*smoothstep(.34,.56,q.y+.09*x);
moon=lerp(moon,float3(.20,.083,.065)+float3(.52,.24,.11)*l*l,copper*.85);
float ridge=smoothstep(.91,1.,l)*fold;
moon+=float3(.035,.051,.08)*ridge*(.5+.5*sin(t*.24+x*6.));
// Rotate the light across the folds without lifting the black sky.
float deep=.5-.5*cos(6.2831853*phase);
float sweep=.5+.5*sin(6.2831853*(phase-.13)+x*3.2-y*2.);
moon*=lerp(float3(1.18,.95,.92),float3(.67,.84,1.22),deep);
moon+=ridge*float3(.041,.049,.064)*sweep;
moon+=copper*float3(.094,.034,.008)*(1.-deep);
// Continuous optical density, no horizon or cutoff height.
float v2=uv.y*uv.y;
float veil=1.-exp(-4.6*v2);
float body=1.-exp(-5.9*v2*v2);
float3 ambient=float3(.047,.066,.128)*(.80+.20*(1.-x));
moon=lerp(ambient,moon,body)*veil+float3(.021,.027,.043)*(1.-oled)*(1.-veil);
moon*=1.-oled*.22;
#ifndef GL_ES
[branch]
#endif
if(night==1.) rgb=moon;
else{
float3 dusk=col*float3(.87,.58,.51)+float3(.095,.035,.085)+float3(.13,.065,.012)*x;
float3 day=lerp(col,dusk,sun);
// Let the first light reach the folds before the sky.
float daylight=1.-night;
float lift=daylight+daylight*(1.-daylight)*(.58*veil+.22*x-.33);
// Light grows through blue hour and warm reflected light before daylight.
float sky=lift*lift*(2.-lift);
float3 twilight=float3(.065,.115,.225)*(.65+.35*veil);
float3 rose=float3(.26,.125,.06)*(.32+.68*x);
float glow=lift*(1.-lift);
float3 sunrise=lerp(moon,day,sky)+4.*glow*lerp(twilight,rose,smoothstep(.12,.76,lift));
rgb=lerp(lerp(moon,day,lift),sunrise,morning);
rgb+=blue*float3(.025,.024,.075)*(1.-warm)*(1.-morning);
}
}
float grain=frac(52.982*frac(dot(v.pos.xy,float2(.06711056,.00583715))))-.5;
rgb+=grain/255.*smoothstep(.0008,.005,max(rgb.r,rgb.b));

// Neutral roll-off only on the brightest daylight and a slow moving pool of light.
float peak=max(rgb.r,max(rgb.g,rgb.b));
float drift=.5+.5*sin(.047*t+4.*x+3.*y);
float roll=protection*smoothstep(.82,1.,peak)*(.025+.012*drift);
return float4(saturate(rgb*(1.-roll)*light),1.);
}