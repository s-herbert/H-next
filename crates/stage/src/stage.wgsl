// Feasibility path for the synthetic limited-range BT.601 fixture.
@group(0) @binding(0) var planes: texture_2d<f32>;
@group(0) @binding(1) var<uniform> time: f32;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f
}

@vertex fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(p * vec2f(2., -2.) + vec2f(-1., 1.), 0., 1.), p);
}

fn sample_at(offset: i32) -> f32 {
    return textureLoad(planes, vec2i(offset % 64, offset / 64), 0).r * 255.;
}

fn hash(p: vec2f) -> f32 {
    return fract(sin(dot(p,vec2f(127.1,311.7))) * 43758.5453);
}

fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let u = smoothstep(vec2f(0.),vec2f(1.),fract(p));
    return mix(mix(hash(i),hash(i+vec2f(1.,0.)),u.x),
               mix(hash(i+vec2f(0.,1.)),hash(i+vec2f(1.)),u.x),u.y);
}

@fragment fn fs(v: Vertex) -> @location(0) vec4f {
    let xy = vec2i(v.uv * vec2f(64.,36.));
    let c = xy.x / 2 + (xy.y / 2) * 32;
    let y = (sample_at(xy.x + xy.y * 64) - 16.) / 219.;
    let u = (sample_at(2304+c)-128.) / 224.;
    let r = (sample_at(2880+c)-128.) / 224.;
    let video = max(vec3f(0.),vec3f(y+1.402*r, y-0.344136*u-0.714136*r, y+1.772*u));
    let p = v.uv * vec2f(4.,9.) + vec2f(time * 0.35,0.);
    let grain = noise(p) + 0.45 * noise(p*2.7);
    let d = (v.uv.y - 0.5) + 0.15 * (grain-0.725);
    let mist = exp(-64.*d*d) * (0.15+0.85*noise(p*vec2f(2.,4.) + vec2f(0.,grain)));
    return vec4f(0.36 * video * video + mist * vec3f(0.05,0.085,0.105),1.);
}
