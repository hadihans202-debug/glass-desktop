let paused=false, engine=60, battery, pending=0, frame, reset, ready=false;
function wake(){
 clearTimeout(pending);
 if(!paused && !document.hidden && ready) { reset=true; pending=setTimeout(frame,0); }
}
window.wallpaperPropertyListener={
 applyGeneralProperties(p){if(p.fps>0)engine=p.fps;wake()},
 setPaused(v){paused=v;wake()}
};
document.addEventListener('visibilitychange',wake);
let resizeTimer;window.addEventListener('resize',()=>{clearTimeout(resizeTimer);resizeTimer=setTimeout(()=>location.reload(),400)});
if(navigator.getBattery)navigator.getBattery().then(b=>{battery=b;b.addEventListener('chargingchange',wake);wake()}).catch(()=>{});
const ease=v=>(v=Math.min(1,Math.max(0,v)),v*v*(3-2*v));
const canvas=document.querySelector('canvas');
canvas.addEventListener('webglcontextlost',e=>{e.preventDefault();ready=false;wake()});
canvas.addEventListener('webglcontextrestored',()=>location.reload());
const image=new Image();
image.onload=()=>{
 const gl=canvas.getContext('webgl2',{alpha:false,antialias:false,depth:false,stencil:false,powerPreference:'low-power'});
 if(!gl){canvas.style.background='center/cover url('+art+')';return}
 const program=gl.createProgram();
 function add(kind,source){
  const s=gl.createShader(kind);gl.shaderSource(s,source);gl.compileShader(s);
  if(!gl.getShaderParameter(s,gl.COMPILE_STATUS))throw Error(gl.getShaderInfoLog(s));
  gl.attachShader(program,s);gl.deleteShader(s);
 }
 add(gl.VERTEX_SHADER,`#version 300 es
 out vec2 uv;
 void main(){uv=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(uv*vec2(2.,-2.)+vec2(-1.,1.),0.,1.);}`);
 add(gl.FRAGMENT_SHADER,document.getElementById('shader').textContent);
 gl.linkProgram(program);
 if(!gl.getProgramParameter(program,gl.LINK_STATUS))throw Error(gl.getProgramInfoLog(program));
 gl.useProgram(program);
 const u={};for(const name of 'fit t amp night sun blue oled phase morning protection light'.split(' '))u[name]=gl.getUniformLocation(program,name);
 let last=0,t=0,next=0,day=-1,rise,set,rate=1,dim=1;
 function upload(){
  const w=canvas.width=Math.max(1,Math.round(innerWidth*devicePixelRatio)),h=canvas.height=Math.max(1,Math.round(innerHeight*devicePixelRatio));
  gl.viewport(0,0,w,h);
  const ratio=(w/h)/(image.width/image.height);
  gl.uniform2f(u.fit,Math.min(1,ratio),Math.min(1,1/ratio));
  const f=Math.min(1,Math.max(w/image.width,h/image.height),gl.getParameter(gl.MAX_TEXTURE_SIZE)/image.width);
  const a=document.createElement('canvas');a.width=Math.round(image.width*f);a.height=Math.round(image.height*f);
  const c=a.getContext('2d',{alpha:false});c.imageSmoothingQuality='high';c.drawImage(image,0,0,a.width,a.height);
  gl.bindTexture(gl.TEXTURE_2D,gl.createTexture());
  gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_WRAP_S,gl.CLAMP_TO_EDGE);gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_WRAP_T,gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D,gl.TEXTURE_MIN_FILTER,gl.LINEAR_MIPMAP_LINEAR);
  gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,a);
  gl.generateMipmap(gl.TEXTURE_2D);a.width=a.height=1;
 }
 upload();
 let idle=false, timer;
 function activity(){if(idle){idle=false;wake()}clearTimeout(timer);timer=setTimeout(()=>{idle=true;wake()},180000)}
 activity();window.addEventListener('pointermove',activity);
 frame=()=>{
  if(!ready||paused||document.hidden)return;
  const ms=performance.now(),dt=reset?0:Math.min(.12,(ms-last)/1000);
  if(reset)next=ms;
  last=ms;reset=false;
  const now=Date.now(),d=Math.floor(now/86400000);
  if(d!==day){day=d;const n=Math.floor((d*86400000-Date.UTC(new Date(now).getUTCFullYear(),0,1))/86400000);[rise,set]=solar[n]}
  const len=(set-rise+24)%24,a=(now%86400000/3600000-rise+24)%24;
  const h=a<len?6+a*12/len:(18+(a-len)*12/(24-len))%24,lead=Math.min(1.35,(24-len)*.24),after=Math.min(4.15,len*.44),dawn=a>=24-lead?a-24:a,fade=Math.min(3,len*.35);
  const n=rise<0?Number(rise===-1):dawn<after?1-ease((dawn+lead)/(lead+after)):ease((a-len+fade)/fade);
  const sun=ease((h-9)/7)*(1-ease((h-18)/3))+.5*ease((h-4)/2)*(1-ease((h-6)/3));
  const save=opts.saver&&battery&&!battery.charging,amplitude=opts.motion/100;
  const target=opts.protect&&idle ? .67:1;
  dim+=(target-dim)*(1-Math.exp(-dt*1.5));rate+=((save ? .65:1)-rate)*(1-Math.exp(-dt*2));
  const still=!amplitude||(save&&(idle||opts.still));
  if(!still)t=(t+dt*amplitude/.42*rate)%(8000*Math.PI);
  gl.uniform1f(u.night,n);gl.uniform1f(u.sun,sun);gl.uniform1f(u.phase,Math.max(0,a-len)/(24-len));
  gl.uniform1f(u.morning,1-ease((dawn-after)/.5));gl.uniform1f(u.blue,4*n*(1-n));gl.uniform1f(u.amp,amplitude);
  gl.uniform1f(u.t,t);gl.uniform1f(u.oled,1);gl.uniform1f(u.protection,+opts.protect);gl.uniform1f(u.light,dim);
  gl.drawArrays(gl.TRIANGLES,0,3);
  const interval=still&&Math.abs(target-dim)<.001?10000:1000/Math.min(engine,opts.limit,save?12:idle?15:60);
  next=Math.max(ms,next+interval);pending=setTimeout(frame,Math.max(0,next-performance.now()));
 };
 ready=true;wake();
};
image.src=art;