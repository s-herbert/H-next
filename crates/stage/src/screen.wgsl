// The mask contains coverage, accent and a 16-bit cluster onset. Moving the mist never moves the baseline or the clock.
struct Settings { view: vec4f, options: vec4f, pan: vec4f, pose: vec4f, orientation: vec4f, delivery: vec4f }
@group(0) @binding(0) var<uniform> s: Settings;
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(2) var words: texture_2d<f32>;
@group(0) @binding(3) var last: texture_2d<f32>;
@group(0) @binding(4) var movie: texture_2d<f32>;
struct Vertex { @builtin(position) clip: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(p * vec2f(2., -2.) + vec2f(-1., 1.), 0., 1.), p);
}
fn hash(p: vec2f) -> f32 {
    var k=fract(vec3f(p.xyx)*vec3f(0.1031,0.1079,0.0973));
    k+=dot(k,k.yzx+33.33);
    return fract((k.x+k.y)*k.z);
}
fn noise(p:vec2f)->f32{
    let a=floor(p);
    let f=smoothstep(vec2f(0.),vec2f(1.),fract(p));
    return mix(mix(hash(a),hash(a+vec2f(1.,0.)),f.x),mix(hash(a+vec2f(0.,1.)),hash(a+vec2f(1.)),f.x),f.y);
}
fn mask(tex:texture_2d<f32>,q:vec2f)->vec3f {
    let uv=q/vec2f(textureDimensions(tex))+0.5;
    if any(abs(uv-0.5)>vec2f(0.5)){return vec3f(0.);}
    let data=textureSampleLevel(tex,linear,uv,0.);
    // Recover the cluster time at a bilinear edge. Transparent texels
    // contain zero and must not drag the timing toward the first letter.
    let onset=(data.b*256.+data.a)/(257.*max(data.g,0.0001));
    return vec3f(data.r,step(0.0001,data.g),onset);
}
fn arrive(glyph:vec3f)->f32 {
    // H allows 240 ms of speech for a glyph to resolve. Only the word
    // already on stage can reveal. No part of a later step enters here.
    let age=(s.view.z-glyph.b)*s.delivery.w;
    let t=smoothstep(-0.240,0.,age);
    return mix(1.,t,glyph.g*(1.-s.options.z));
}
fn ink(tex:texture_2d<f32>,pos:vec2f)->f32{
    let glyph=mask(tex,pos);
    return glyph.r*arrive(glyph);
}
// Invert the perspective projection of the draggable caption plane.
// The picture and controls stay at their own depth.
fn onPlane(q:vec2f, size:vec2f) -> vec2f {
    let a=s.pose.zw;
    let co=cos(a);
    let si=sin(a);
    let right=vec3f(co.x,0.,-si.x);
    let down=vec3f(si.x*si.y, co.y, co.x*si.y);
    let normal=cross(right,down);
    let d=max(540.,size.x*1.15);
    let eye=vec3f(0.,0.,d);
    let ray=vec3f(q-s.pose.xy,-d);
    let denom=dot(normal,ray);
    if denom>=-0.0001 {return vec2f(100000.);}
    let local=eye-ray*(d*normal.z/denom);
    return vec2f(dot(local,right),dot(local,down));
}
@fragment fn fs(vertex:Vertex)->@location(0) vec4f {
    let p=vertex.uv-0.5;
    let time=s.view.w;
    let phase=s.view.z;
    let sz=s.view.xy;
    let q=onPlane(p*sz,sz);
    let motion=1.-s.options.z;
    let elapsed=s.delivery.x;
    let exit=smoothstep(0.,1.,s.delivery.y);
    let emergence=mix(1.,smoothstep(0.,0.18,elapsed),motion);
    let field=p*vec2f(4.,8.)+vec2f(-time*0.29,time*0.05);
    let swirl=noise(field+0.6*noise(field*1.8));
    let flow=noise(field*vec2f(2.2,8.)+swirl*1.6);
    let haze=exp(-36.*pow(abs(p.y-s.pose.y/sz.y+(swirl-0.5)*0.18),2.));
    let strand=pow(max(flow,0.),4.)*0.24;
    let veil=haze*(0.12+0.72*swirl+strand)*(1.-smoothstep(0.22,0.52,abs(p.x)));
    // Quiet, static folds in the background. Screen-space grain keeps the
    // shadows smooth on 8-bit panels without adding a new animation clock.
    let arch=0.20*sin(p.x*5.5)-0.05;
    let rim=0.026*sin(6.0*p.x+0.9);
    let band=p.y+arch;
    let soft=exp(-9.*abs(band))*(0.44+0.56*smoothstep(0.,0.42,abs(p.x)));
    let sweep=exp(-30.*abs(band+rim))*smoothstep(0.09,0.42,abs(p.x));
    let wash=mix(vec3f(0.008,0.046,0.047),vec3f(0.021,0.026,0.068),smoothstep(-0.36,0.36,p.x));
    let grain=(hash(floor(vertex.clip.xy))-0.5)*0.002;
    var rgb=vec3f(0.003,0.0045,0.008)+veil*vec3f(0.016,0.029,0.037);
    rgb+=wash*(0.63*soft+0.3*sweep)+grain;
    if s.options.x>0.5 {
        let raw=vec2f(textureDimensions(movie));
        let transpose=s.orientation.x>0.5;
        let dims=select(raw,raw.yx,transpose);
        let fit=min(sz.x/dims.x,sz.y/dims.y)*s.options.w;
        let oriented=(p-s.pan.xy)*s.orientation.yz*sz/(dims*fit);
        let uv=select(oriented,oriented.yx,transpose)+0.5;
        if all(abs(uv-0.5)<vec2f(0.5)){
            let picture=textureSampleLevel(movie,linear,uv,0.).rgb;
            // A local veil follows the dragged plane so white video
            // never drowns out the highlighted word.
            let focus=exp(-5.2*pow(abs(q.y/max(8.,f32(textureDimensions(words).y))),2.));
            rgb=picture*(1.-max(0.61*haze,0.84*focus)*(1.-s.pan.z)*(1.-exit));
        }
    }
    if s.pan.z<0.5 && exit<1. {
        let height=f32(textureDimensions(words).y);
        let shift=s.delivery.z*(1.-smoothstep(0.,0.105,elapsed));
        let drift=vec2f(shift+exit*height*0.022*(flow-0.5),
            height*(0.022*(1.-emergence)-0.13*exit));
        let pos=q-drift*motion;
        let glyph=mask(words,pos);
        let arrived=arrive(glyph);
        let sweep=smoothstep(glyph.b-0.055,glyph.b+0.105,phase);
        let light=mix(vec3f(0.41,0.56,0.57),mix(vec3f(0.63,0.88,0.85),vec3f(0.99,1.,1.),sweep),glyph.g);
        let departure=smoothstep(0.,0.35,elapsed);
        if s.options.y>0. && departure<1. && motion>0. {
            // Keep one faint trace. It rises above the new baseline.
            let prev=mask(last,q+vec2f(0.,(0.14+departure*0.23)*height));
            rgb+=prev.r*s.options.y*(1.-departure)*vec3f(0.065,0.098,0.10);
        }
        let dissolve=1.-smoothstep(0.,1.,exit+(swirl-0.5)*exit*(1.-exit)*1.6);
        if all(abs(pos) < vec2f(textureDimensions(words))*0.5+16.) {
            let edge=ink(words,pos-vec2f(0.6,1.35));
            let side=ink(words,pos-vec2f(0.6,2.4));
            rgb=mix(rgb,vec3f(0.034,0.071,0.075),dissolve*max(edge,side*0.62));
            if motion>0. {
                var glow=0.;
                for(var tap=0;tap<12;tap++){
                    let t=f32(tap)+0.5;
                    let dir=vec2f(cos(t*2.39996),sin(t*2.39996));
                    glow+=ink(words,pos+dir*(sqrt(t)*height*0.007))*(1.-t/12.);
                }
                rgb+=glow*vec3f(0.004,0.009,0.009)*dissolve*(1.-emergence*0.76+exit);
            }
        }
        rgb=mix(rgb,light,glyph.r*arrived*mix(0.90,1.,emergence)*dissolve);
    }
    return vec4f(rgb,1.);
}
