export const screenVertex = `#version 300 es
out vec2 uv;
void main(){
 vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));
 uv=p;
 gl_Position=vec4(p.x*2.-1.,1.-p.y*2.,0.,1.);
}`
export const ambient = `#version 300 es
precision highp float;
in vec2 uv;
uniform sampler2D picture;
uniform sampler2D frame;
uniform float clock;
uniform float motion;
uniform float dim;
uniform float reading;
uniform float aspect;
uniform vec2 movie;
uniform int effect;
out vec4 color;
float hash(vec2 p){vec3 q=fract(vec3(p.xyx)*vec3(443.897,441.423,437.195));q+=dot(q,q.yzx+19.19);return fract((q.x+q.y)*q.z);}
vec3 sky(vec2 p){
 float t=clock*motion;
 float depth=smoothstep(.646,.86,p.y);
 float water=depth*smoothstep(.44,.62,p.x)*(1.-smoothstep(.77,.85,p.x));
 float ripple=sin(p.y*487.-t*2.3)+.42*sin(p.y*836.+t)+sin(191.*p.y+2.*t+p.x*16.);
 vec2 o=vec2(.005*ripple,.00093*sin(p.y*140.+t*1.85+p.x*38.))*water;
 vec3 rgb=texture(picture,p+o).rgb;
 float dawn=(1.-smoothstep(.02,.27,distance((p-vec2(.704,.34))*vec2(aspect,1.),vec2(0.))));
 rgb+=vec3(1.,.76,.54)*dawn*(.032+.023*sin(t*.52));
 float atmosphere=1.-smoothstep(.15,.6,p.y);
 rgb+=rgb*atmosphere*.085*sin(p.x*46.+sin(5.*p.y+t*.18)*2.+t*.32)*sin(p.y*82.+p.x*38.-t*.41);
 // Sparse points brighten independently, with no noise texture allocation.
 vec2 grid=vec2(p.x*aspect,p.y)*16.;
 vec2 cell=floor(grid);
 float f=hash(cell);
 float d=length(fract(grid)-vec2(.13+.74*f,.13+.74*hash(cell+3.1)));
 float pulse=max(0.,sin(t*(.45+f)+238.*f));
 rgb+=vec3(.92,.85,.72)*step(.72,f)*atmosphere*pulse*(.72*(1.-smoothstep(.002,.019,d))+.14*(1.-smoothstep(.01,.09,d)));
 return rgb;
}
vec3 video(vec2 p){
 vec2 xy=(p-.5)/movie;
 if(effect==4){
  float a=.56*sin(clock*.57)*exp(-7.*dot(xy,xy));xy=mat2(cos(a),-sin(a),sin(a),cos(a))*xy;
 }
 xy+=.5;
 if(any(lessThan(xy,vec2(0.)))||any(greaterThan(xy,vec2(1.))))return vec3(.015,.018,.034);
 vec3 v=texture(frame,xy).rgb;
 if(effect==1){
  vec2 b=vec2(.004,.002);
  vec3 light=(texture(frame,xy+b).rgb+texture(frame,xy-b).rgb+texture(frame,xy+b.yx).rgb+texture(frame,xy-b.yx).rgb)*.25;
  v=mix(v,light,.21)+light*light*vec3(.4,.23,.32);
 }
 if(effect==2){
   float shift=.0035+.0015*sin(clock*1.6);
   v.r=texture(frame,xy+vec2(shift,0.)).r;
   v.b=texture(frame,xy-vec2(shift,0.)).b;
 }
 if(effect==3)v*=.88+.12*cos(3.14159*gl_FragCoord.y);
 return v*(1.-dim);
}
void main(){
 bool hasVideo=movie.x>0.;
 vec3 rgb=hasVideo?video(uv):sky(uv);
 float vignette=smoothstep(.22,.82,length((uv-.5)*vec2(.85,1.1)));
 rgb*=1.-vignette*.32;
 if(!hasVideo)rgb=mix(rgb,vec3(.022,.025,.069),reading*(.39+.43*(1.-smoothstep(.05,.62,length(uv-vec2(.5,.46))))));
 else rgb*=1.-.51*smoothstep(.64,1.,uv.y)-.31*(1.-smoothstep(0.,.2,uv.y));
 rgb+=(hash(gl_FragCoord.xy)-.5)*.024;
 color=vec4(rgb,1.);
}`
export const wordVertex = `#version 300 es
layout(location=0) in vec2 position;
layout(location=1) in vec2 loc;
layout(location=2) in float appeared;
layout(location=3) in float offset;
uniform float now;
uniform float speed;
uniform float aspect;
uniform vec3 transform;
out vec2 uv;
out float alpha;
out float shine;
void main(){
 float dt=clamp((now-appeared)*speed/320.,0.,1.);
 float ease=1.-pow(1.-dt,3.);
 vec2 p=position-vec2(.5,.45);
 p*=transform.y;
 float burst=sin(dt*3.14159);
 p.x+=transform.x+(1.-ease)*.009/aspect;
 p.y+=.023*(1.-ease)-.003*burst;
 p+=vec2(.5,.45);
 gl_Position=vec4(2.*p.x-1.,1.-2.*p.y,0.,1.);
 uv=loc;
 alpha=transform.z*smoothstep(.01,.69,dt);
 shine=burst*(1.2-offset*.6);
}`
export const wordFragment = `#version 300 es
precision highp float;
uniform sampler2D atlas;
in vec2 uv;
in float alpha;
in float shine;
out vec4 color;
void main(){
 vec4 ink=texture(atlas,uv);
 vec2 px=1./vec2(textureSize(atlas,0));
 float above=texture(atlas,uv-vec2(0.,px.y*1.45)).a;
 float below=texture(atlas,uv+vec2(0.,px.y*1.6)).a;
 float edge=(below-above)*.36;
 color=vec4(ink.rgb*(1.+edge)+vec3(.42,.25,.13)*shine,ink.a*alpha);
}`
