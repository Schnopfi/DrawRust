struct CameraUniform {
    offset: vec2<f32>,
    zoom: f32,
    _pad0: f32,
    viewport: vec2<f32>,
    _pad1: vec2<f32>,
}

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

@group(1) @binding(0)
var img_tex: texture_2d<f32>;
@group(1) @binding(1)
var img_sampler: sampler;

struct ImageVertexInput {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) alpha: f32,
}

struct ImageVertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
}

@vertex
fn vs_main(in: ImageVertexInput) -> ImageVertexOutput {
    let screen = (in.pos - camera.offset) * camera.zoom + camera.viewport * 0.5;
    let ndc_x = (screen.x / max(camera.viewport.x, 1.0)) * 2.0 - 1.0;
    let ndc_y = 1.0 - (screen.y / max(camera.viewport.y, 1.0)) * 2.0;

    var out: ImageVertexOutput;
    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = in.uv;
    out.alpha = in.alpha;
    return out;
}

@fragment
fn fs_main(in: ImageVertexOutput) -> @location(0) vec4<f32> {
    let c = textureSample(img_tex, img_sampler, in.uv);
    return vec4<f32>(c.rgb, c.a * in.alpha);
}
