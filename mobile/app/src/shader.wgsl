// The client's own arithmetic, read from its shaders: DirectionalLight_3, SkyLight_3, Fog_3 and
// Post_3, with runtimeterrain_*_def, simpleRigid*_Def and tintMask*_Def, folded into one pass.
// Everything stays in gamma space. The client keeps 2^-light in its light buffer, so fog blends
// there, and its last pass turns light into colour with a curve.

struct Globals {
    view_proj: mat4x4f,
    // Clip space to a world direction from the camera.
    to_ray: mat4x4f,
    camera: vec4f,
    // Towards the sun; w: how much of the ground's shine is drawn.
    sun: vec4f,
    sun_color: vec4f,
    // rgb; a: ambient brightness.
    fog_color: vec4f,
    // Fog near and far, then the range over which the world fades into the sky.
    fog_range: vec4f,
    // Two horizon pictures: tint and opacity, then their bottom and top elevation in degrees.
    ring_color: array<vec4f, 2>,
    ring_range: array<vec4f, 2>,
    // Size in pixels, time in seconds.
    screen: vec4f,
    // The camera's upward direction; w: how dark the shadows of standing things are.
    camera_up: vec4f,
    // The player's middle; w: 0, or how many metres before them nobody is to be in the way.
    player: vec4f,
    // From the world into the picture of those shadows, see scene/shade.rs.
    shade: mat4x4f,
    lamps: array<Lamp, 12>,
    // For each cell of the picture, row by row, the lamps that can reach what it shows, as bits.
    cells: array<vec4u, 128>,
}

const CELLS = vec2f(32.0, 16.0);

fn cell_lamps(pixel: vec2f) -> u32 {
    let at = vec2u(clamp(pixel / g.screen.xy * CELLS, vec2f(0.0), CELLS - 1.0));
    let i = at.y * u32(CELLS.x) + at.x;
    return g.cells[i / 4u][i % 4u];
}

struct Lamp {
    // The place; w: 1 / how far it shines, or 0 for no lamp.
    at: vec4f,
    color: vec4f,
}

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var repeat_sampler: sampler;
@group(0) @binding(2) var clamp_sampler: sampler;
@group(0) @binding(3) var ambient_map: texture_2d<f32>;
@group(0) @binding(4) var dome_map: texture_2d<f32>;
@group(0) @binding(5) var ring_map: texture_2d<f32>;
@group(0) @binding(6) var ring_map_2: texture_2d<f32>;
@group(0) @binding(7) var glint_map: texture_2d<f32>;
@group(0) @binding(8) var shade_map: texture_depth_2d;
@group(0) @binding(9) var shade_sampler: sampler_comparison;

const PI = 3.14159265;

fn sky(dir: vec3f) -> vec3f {
    let elevation = asin(clamp(dir.y, -1.0, 1.0));
    var color = textureSampleLevel(dome_map, clamp_sampler, vec2f(0.5, 0.5 - elevation / PI), 0.0).rgb;
    let turn = atan2(dir.z, dir.x) / (2.0 * PI);
    color = ringed(color, ring_map, 0, turn, elevation);
    // The second is there only while the sky changes.
    if g.ring_color[1].a > 0.0 {
        color = ringed(color, ring_map_2, 1, turn, elevation);
    }
    return color;
}

fn ringed(behind: vec3f, map: texture_2d<f32>, i: i32, turn: f32, elevation: f32) -> vec3f {
    let range = g.ring_range[i];
    let v = (range.y - degrees(elevation)) / (range.y - range.x);
    let ring = textureSampleLevel(map, repeat_sampler, vec2f(turn, clamp(v, 0.004, 0.996)), 0.0);
    let inside = step(0.0, v) * step(v, 1.0);
    return mix(behind, ring.rgb * g.ring_color[i].rgb, ring.a * g.ring_color[i].a * inside);
}

// Unlike the dome, the ambient picture has the light from above in its bottom row: every one the
// client ships is dark at the top.
fn ambient(n: vec3f) -> vec3f {
    let uv = vec2f(atan2(n.z, n.x) / (2.0 * PI) + 0.5, 0.5 + asin(clamp(n.y, -1.0, 1.0)) / PI);
    return textureSampleLevel(ambient_map, clamp_sampler, uv, 0.0).rgb * g.fog_color.a;
}

// How much of the sun reaches a place: four looks around it, each of four texels, and all of it beyond the
// picture's edge.
fn sunshine(world: vec3f, normal: vec3f) -> f32 {
    if g.camera_up.w <= 0.0 { return 1.0; }
    // (R) A little off the surface and towards the sun, or it would lie in its own shadow.
    let at = (g.shade * vec4f(world + normal * 0.08 + g.sun.xyz * 0.12, 1.0)).xyz;
    // It fades with the way from the camera now, which is up to 6 m from the picture's middle (shade.rs, `STEP`).
    let away = abs((g.shade * vec4f(world - g.camera.xyz, 0.0)).xy);
    let edge = smoothstep(0.7, 0.88, max(away.x, away.y));
    // Behind the picture's far end nothing is known.
    if edge >= 1.0 || at.z <= 0.0 { return 1.0; }
    let uv = at.xy * vec2f(0.5, -0.5) + 0.5;
    let texel = 1.0 / f32(textureDimensions(shade_map).x);
    var sun = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let off = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
        sun += textureSampleCompareLevel(shade_map, shade_sampler, uv + off * texel, at.z) * 0.25;
    }
    return mix(1.0, sun, (1.0 - edge) * g.camera_up.w);
}

// Light leaving a surface, before `shown`.
fn lit(texture_color: vec3f, normal: vec3f, world: vec3f) -> vec3f {
    let albedo = saturate(texture_color);
    let v = normalize(g.camera.xyz - world);
    let bent = normalize(normal - v * 0.5 * dot(normal, v) * (0.5 + 0.5 * dot(v, g.sun.xyz)));
    let x = saturate(dot(bent, g.sun.xyz));
    let sun = g.sun_color.rgb * 0.5 * (x + 4.0 * x * x - 3.0 * x * x * x) * sunshine(world, normal);
    // Sky light deepens the colours of a surface, less so at its edge and where it faces down.
    let up = dot(normal, g.camera_up.xyz);
    let edge = 0.25 + 0.5 * saturate(1.0 - up) * (1.0 - abs(dot(normal, v)));
    let sky_albedo = albedo * albedo + edge * 2.0 * albedo * (1.0 - albedo);
    return albedo * sun + sky_albedo * ambient(normal);
}

// What the lamps around give an object or a person, after PointLight_3; its glints are left out.
// `lamps` has a bit for each lamp that can reach it.
fn lamplit(texture_color: vec3f, normal: vec3f, world: vec3f, lamps: u32) -> vec3f {
    if lamps == 0u { return vec3f(0.0); }
    let albedo = saturate(texture_color);
    let v = normalize(g.camera.xyz - world);
    let facing = dot(normal, v);
    let bent = normalize(normal - v * 0.5 * facing);
    var light = vec3f(0.0);
    for (var rest = lamps; rest != 0u; rest &= rest - 1u) {
        let i = countTrailingZeros(rest);
        let way = (g.lamps[i].at.xyz - world) * g.lamps[i].at.w;
        // A lamp behind the surface, as the camera sees it, counts as nearer.
        let across = way - min(dot(v, way), 0.0) * v;
        let left = 1.0 - saturate(dot(across, across));
        if left <= 0.0 { continue; }
        let x = saturate(dot(bent, normalize(way)));
        light += g.lamps[i].color.rgb * left * left * (x + 4.0 * x * x - 3.0 * x * x * x);
    }
    return albedo * light * 0.5 * saturate(facing + 1.0);
}

// The client's last pass: darker towards the corners, most where it is dark already, then its film curve. Its bloom
// and distance blur are left out.
fn shown(light: vec3f, pixel: vec4f) -> vec3f {
    let corner = (pixel.xy / g.screen.xy - 0.5) * vec2f(1.32, 1.5);
    let dark = saturate(1.0 - dot(light, vec3f(0.333)));
    let y = exp2(-min(light * (1.125 - (0.125 + dark * dark) * dot(corner, corner)), vec3f(1.5)));
    return saturate(((5.10188 * y - 11.1024) * y + 5.93738) * y + 0.063146);
}

// `light` as the camera sees it through the fog, as a colour for the screen.
fn fogged(light: vec3f, world: vec3f, pixel: vec4f) -> vec3f {
    let ray = world - g.camera.xyz;
    let distance = length(ray);
    let fog = saturate((distance - g.fog_range.x) / (g.fog_range.y - g.fog_range.x));
    let fade = saturate((distance - g.fog_range.z) / (g.fog_range.w - g.fog_range.z));
    var far = g.fog_color.rgb;
    // Most of a picture is near, and the sky's three pictures cost.
    if fade > 0.0 { far = mix(far, sky(ray / distance), fade); }
    let seen = mix(exp2(-light), exp2(-far), max(fog, fade));
    return shown(-log2(max(seen, vec3f(1e-4))), pixel);
}

// --- sky ---

struct SkyOut {
    @builtin(position) clip: vec4f,
    @location(0) ray: vec3f,
}

@vertex fn sky_vs(@builtin(vertex_index) i: u32) -> SkyOut {
    let xy = vec2f(f32(i & 1u), f32(i >> 1u)) * 4.0 - 1.0;
    // Depth is reversed: 0 is the far end.
    return SkyOut(vec4f(xy, 0.0, 1.0), (g.to_ray * vec4f(xy, 0.0, 1.0)).xyz);
}

@fragment fn sky_fs(in: SkyOut) -> @location(0) vec4f {
    return vec4f(shown(sky(normalize(in.ray)), in.clip), 1.0);
}

// --- terrain ---

struct Ground {
    // Repeats per tile of the five layers.
    repeats: array<vec4f, 2>,
}

@group(1) @binding(0) var<uniform> ground: Ground;
@group(1) @binding(1) var mask_map: texture_2d<f32>;
@group(1) @binding(2) var layer0: texture_2d<f32>;
@group(1) @binding(3) var layer1: texture_2d<f32>;
@group(1) @binding(4) var layer2: texture_2d<f32>;
@group(1) @binding(5) var layer3: texture_2d<f32>;
@group(1) @binding(6) var layer4: texture_2d<f32>;

struct TerrainOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec4f,
    @location(3) color: vec3f,
    @location(4) glow: vec3f,
}

@vertex fn terrain_vs(
    @location(0) position: vec3f,
    @location(1) normal: vec4f,
    @location(2) color: vec4f,
    @location(3) glow: vec4f,
    @location(4) uv: vec4f,
) -> TerrainOut {
    // A colour register holds 0 to 1, so the doubled colour darkens and never brightens.
    return TerrainOut(g.view_proj * vec4f(position, 1.0), position, normal.xyz, uv, saturate(color.rgb * 2.0), glow.rgb);
}

@fragment fn terrain_fs(in: TerrainOut) -> @location(0) vec4f {
    let mask = textureSample(mask_map, clamp_sampler, in.uv.xy);
    let uv = in.uv.zw;
    // A layer's alpha is how much it shines.
    var texel = textureSample(layer0, repeat_sampler, uv * ground.repeats[0].x);
    texel = mix(texel, textureSample(layer1, repeat_sampler, uv * ground.repeats[0].y), mask.r);
    texel = mix(texel, textureSample(layer2, repeat_sampler, uv * ground.repeats[0].z), mask.a);
    texel = mix(texel, textureSample(layer3, repeat_sampler, uv * ground.repeats[0].w), mask.g);
    texel = mix(texel, textureSample(layer4, repeat_sampler, uv * ground.repeats[1].x), mask.b);
    let ground = texel.rgb * in.color;
    let normal = normalize(in.normal);
    // The lamps are in the ground already, as in the client's shader for simple machines, runtimeterrain_*.
    var light = lit(ground, normal, in.world) + saturate(ground) * in.glow;
    if g.sun.w > 0.0 { light += shine(normal, in.world, texel.a) * g.sun.w; }
    return vec4f(fogged(light, in.world, in.clip), 1.0);
}

// The sun and the sky mirrored in the ground, after the same shader.
fn shine(normal: vec3f, world: vec3f, gloss: f32) -> vec3f {
    let v = normalize(g.camera.xyz - world);
    let across = saturate(dot(normal, normalize(v + g.sun.xyz)));
    let glint = textureSampleLevel(glint_map, clamp_sampler, vec2f(across, gloss), 0.0).r;
    let sun = glint * saturate(4.0 * dot(normal, g.sun.xyz)) * g.sun_color.rgb;
    let up = saturate(dot(normal, g.camera_up.xyz));
    let edge = pow(1.0 - saturate(dot(normal, v)), 5.0);
    let mirror = gloss * up * mix(1.0, edge, saturate(2.0 * (1.0 - gloss * up) - 0.5));
    return sun + ambient(reflect(-v, normal)) * mirror;
}

// --- models ---

struct Material {
    tint: vec4f,
    // x: how the tint applies (see scene.rs), y: alpha threshold, z: opacity
    mode: vec4f,
    // Of a light beam: density, intensity, fall-off, metres of soft edge or 0.
    beam: vec4f,
}

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var diffuse_map: texture_2d<f32>;
@group(1) @binding(2) var second_map: texture_2d<f32>;

struct ModelIn {
    @location(0) position: vec3f,
    @location(1) normal: vec4f,
    @location(2) uv: vec4f,
    @location(3) weights: vec4f,
    @location(4) bones: vec4u,
}

struct ModelOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec4f,
    @location(3) @interpolate(flat) lamps: u32,
}

@vertex fn model_vs(
    in: ModelIn,
    // Rows of the placement matrix.
    @location(5) row0: vec4f,
    @location(6) row1: vec4f,
    @location(7) row2: vec4f,
    @location(8) lamps: u32,
) -> ModelOut {
    let p = vec4f(in.position, 1.0);
    let world = vec3f(dot(row0, p), dot(row1, p), dot(row2, p));
    // The cofactors turn a normal rightly when the axes are scaled differently; the length is mended
    // after the interpolation.
    let n = in.normal.xyz;
    let c0 = cross(row1.xyz, row2.xyz);
    let mirrored = select(1.0, -1.0, dot(row0.xyz, c0) < 0.0);
    let normal = mirrored * vec3f(dot(c0, n), dot(cross(row2.xyz, row0.xyz), n), dot(cross(row0.xyz, row1.xyz), n));
    return ModelOut(g.view_proj * vec4f(world, 1.0), world, normal, in.uv, lamps);
}

@group(2) @binding(0) var<uniform> palette: array<mat4x4f, 128>;

// The lamps that reach a character, from where its first bone is.
fn reaching_character() -> u32 {
    // (R) Metres, about a dragon's length.
    let size = 8.0;
    var lamps = 0u;
    for (var i = 0u; i < 12u; i++) {
        let at = g.lamps[i].at;
        if at.w > 0.0 && distance(at.xyz, palette[0][3].xyz) < size + 1.0 / at.w { lamps |= 1u << i; }
    }
    return lamps;
}

@vertex fn skin_vs(in: ModelIn) -> ModelOut {
    // Bytes rarely add up to exactly 1, and in world coordinates a 1/255 is metres.
    let w = in.weights / dot(in.weights, vec4f(1.0));
    let bone = palette[in.bones.x] * w.x + palette[in.bones.y] * w.y + palette[in.bones.z] * w.z + palette[in.bones.w] * w.w;
    let world = (bone * vec4f(in.position, 1.0)).xyz;
    let normal = (bone * vec4f(in.normal.xyz, 0.0)).xyz;
    return ModelOut(g.view_proj * vec4f(world, 1.0), world, normal, in.uv, reaching_character());
}

fn surface(in: ModelOut, texel: vec4f) -> vec3f {
    var color = texel.rgb;
    let second = textureSample(second_map, repeat_sampler, in.uv.zw);
    switch u32(material.mode.x) {
        case 1u: { color *= material.tint.rgb; }
        case 2u: { color = mix(color, color * material.tint.rgb, texel.a); }
        case 3u: { color = mix(color, color * material.tint.rgb, second.r); }
        case 4u: { color = mix(mix(color, color * material.tint.rgb, texel.a), second.rgb, second.a); }
        default: {}
    }
    return color;
}

fn shone(color: vec3f, in: ModelOut) -> vec3f {
    let normal = normalize(in.normal);
    return lit(color, normal, in.world) + lamplit(color, normal, in.world, in.lamps & cell_lamps(in.clip.xy));
}

fn opaque(in: ModelOut) -> vec4f {
    let color = surface(in, textureSample(diffuse_map, repeat_sampler, in.uv.xy));
    return vec4f(fogged(shone(color, in), in.world, in.clip), 1.0);
}

fn cutout(in: ModelOut) -> vec4f {
    let texel = textureSample(diffuse_map, repeat_sampler, in.uv.xy);
    let color = surface(in, texel);
    // Sharpen the edge to one pixel for alpha-to-coverage.
    let alpha = saturate((texel.a - material.mode.y) / max(fwidth(texel.a), 0.0001) + 0.5);
    if alpha <= 0.0 { discard; }
    return vec4f(fogged(shone(color, in), in.world, in.clip), alpha);
}

@fragment fn opaque_fs(in: ModelOut) -> @location(0) vec4f { return opaque(in); }
@fragment fn cutout_fs(in: ModelOut) -> @location(0) vec4f { return cutout(in); }
@fragment fn blend_fs(in: ModelOut) -> @location(0) vec4f { return blended(in); }

// Characters have their own three: a `discard` in those of the world would cost everywhere.
@fragment fn skin_opaque_fs(in: ModelOut) -> @location(0) vec4f {
    // The picture first: on Vulkan a pixel that is gone takes the sharpness of its neighbours with it.
    let color = opaque(in);
    if in_the_way(in) { discard; }
    return color;
}

@fragment fn skin_cutout_fs(in: ModelOut) -> @location(0) vec4f {
    let color = cutout(in);
    if in_the_way(in) { discard; }
    return color;
}

@fragment fn skin_blend_fs(in: ModelOut) -> @location(0) vec4f {
    let color = blended(in);
    if in_the_way(in) { discard; }
    return color;
}

// Whoever stands between the camera and the player has a hole there, with a soft edge of dots.
fn in_the_way(in: ModelOut) -> bool {
    if g.player.w <= 0.0 { return false; }
    let to_player = g.player.xyz - g.camera.xyz;
    let far = length(to_player);
    let gap = in.world - g.camera.xyz;
    let along = dot(gap, to_player / far);
    if along > far - g.player.w { return false; }
    // (R) Metres round the player that are free, and where the edge ends; as wide in the picture before them.
    let aside = length(gap - to_player / far * along) * far / max(along, 0.1);
    // (R) Right before the camera even a shoulder fills the picture.
    let seen = min(smoothstep(1.3, 2.2, aside), smoothstep(1.0, 2.5, length(gap)));
    return seen <= fract(52.9829189 * fract(dot(floor(in.clip.xy), vec2f(0.06711056, 0.00583715))));
}

// Only the depth is kept, and nothing where a leaf has a hole.
@fragment fn shade_fs(in: ModelOut) {
    if textureSample(diffuse_map, repeat_sampler, in.uv.xy).a < material.mode.y { discard; }
}

fn blended(in: ModelOut) -> vec4f {
    let texel = textureSample(diffuse_map, repeat_sampler, in.uv.xy);
    let color = shone(surface(in, texel), in);
    return vec4f(fogged(color, in.world, in.clip), texel.a * material.mode.z);
}

// After LightBeam_Def: a hull whose far side shines, most where it is seen straight on and nothing at its
// outline, and less the nearer it is. The client softens its edge by how far behind it the picture is. That
// depth cannot be read here, so it is reckoned from the height over the land that `uv.z` has (library.rs).
@fragment fn beam_fs(in: ModelOut) -> @location(0) vec4f {
    let texel = textureSample(diffuse_map, repeat_sampler, in.uv.xy);
    let ray = in.world - g.camera.xyz;
    let gap = length(ray);
    let facing = saturate(dot(normalize(in.normal), ray / gap));
    let depth = 1.0 - exp(-material.beam.x / in.clip.w);
    let far = 1.0 - smoothstep(g.fog_range.z * 0.5, g.fog_range.z, gap);
    let soft = select(1.0, saturate(in.uv.z * in.clip.w / max(-ray.y * material.beam.w, 1e-4)), material.beam.w > 0.0 && ray.y < 0.0);
    let light = texel.rgb * material.tint.rgb * texel.a * material.beam.y * pow(max(facing, 1e-4), material.beam.z) * depth * far * soft;
    // The client adds light before its last pass, this adds colour after it: the same where it is dark behind.
    return vec4f(shown(light, in.clip), 0.0);
}

// (R) A simple stand-in for the client's refracting water: two scrolling ripple layers over the
// water's own colour, more sky at a glancing angle.
@fragment fn water_fs(in: ModelOut) -> @location(0) vec4f {
    let t = g.screen.z * 0.03;
    let a = textureSample(diffuse_map, repeat_sampler, in.world.xz * 0.05 + vec2f(t, t * 0.6)).xy;
    let b = textureSample(diffuse_map, repeat_sampler, in.world.zx * 0.08 - vec2f(t * 0.7, t)).xy;
    let ripple = (a + b - 1.0) * 0.35;
    let normal = normalize(vec3f(ripple.x, 1.0, ripple.y));
    let view = normalize(g.camera.xyz - in.world);
    let fresnel = pow(1.0 - saturate(dot(normal, view)), 3.0);
    let glint = pow(saturate(dot(normal, normalize(view + g.sun.xyz))), 90.0);
    let color = mix(material.tint.rgb, sky(reflect(-view, normal)), 0.15 + 0.6 * fresnel) + glint * g.sun_color.rgb;
    return vec4f(fogged(color, in.world, in.clip), mix(0.72, 0.96, fresnel));
}

// --- effects ---

struct EffectOut {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    // The same without the scroll, for the mask.
    @location(3) still: vec2f,
}

// The material's tint is: how fast the picture scrolls, whether the sun lights it, whether it is a
// ribbon; its mode is how it mixes: 0 covers, 1 adds light, 2 takes light away.
@vertex fn effect_vs(
    @builtin(vertex_index) i: u32,
    @location(0) start: vec4f,
    @location(1) end: vec4f,
    @location(2) side0: vec4f,
    @location(3) side1: vec4f,
    @location(4) color0: vec4f,
    @location(5) color1: vec4f,
) -> EffectOut {
    // Two triangles: 0 1 2, 3 2 1.
    let corner = select(i, 6u - i, i > 2u);
    let s = f32(corner & 1u);
    let t = f32(corner >> 1u);
    let world = mix(start.xyz, end.xyz, s) + mix(side0.xyz, side1.xyz, s) * (1.0 - 2.0 * t);
    let uv = vec2f(mix(start.w, end.w, s), t);
    var clip = g.view_proj * vec4f(world, 1.0);
    // As deep as if it were nearer; depth is near / w.
    clip.z *= clip.w / max(clip.w - side0.w, 0.2);
    return EffectOut(clip, world, uv + vec2f(material.tint.x * g.screen.z, 0.0), mix(color0, color1, s), uv);
}

@fragment fn effect_fs(in: EffectOut) -> @location(0) vec4f {
    let smooth_texel = textureSample(diffuse_map, clamp_sampler, in.uv);
    let texel = select(smooth_texel, textureSample(diffuse_map, repeat_sampler, in.uv), material.tint.z + abs(material.tint.x) > 0.0);
    let distance = distance(in.world, g.camera.xyz);
    // Too near, one spark would fill the screen; far away the air takes it.
    let near = smoothstep(0.3, 1.0, distance);
    let far = 1.0 - smoothstep(g.fog_range.z * 0.5, g.fog_range.z, distance);
    let mask = textureSample(second_map, clamp_sampler, in.still);
    let alpha = saturate(texel.a * in.color.a * mask.r * mask.a) * near * far;
    var color = texel.rgb * in.color.rgb;
    // What is mixed otherwise than by covering has no fog of its own: it goes with the distance.
    if material.tint.y > 0.0 && material.mode.x == 0.0 {
        // Half towards the camera, half up: a puff has no surface of its own.
        let normal = normalize(g.camera.xyz - in.world + vec3f(0.0, distance, 0.0));
        color = fogged(lit(color, normal, in.world), in.world, in.clip);
    }
    return vec4f(saturate(color) * alpha, alpha);
}

// --- on-screen controls ---

@group(1) @binding(0) var font_map: texture_2d<f32>;

struct HudOut {
    @builtin(position) clip: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
    // x: 0 disc, 1 glyph, 3 picture; y: size of one pixel in uv units; z: ring width, 0 for a full disc
    @location(2) shape: vec3f,
}

@vertex fn hud_vs(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) shape: vec3f,
) -> HudOut {
    let xy = position / g.screen.xy * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return HudOut(vec4f(xy, 0.0, 1.0), uv, color, shape);
}

// The same shapes in the world.
@vertex fn paint_vs(
    @location(0) position: vec3f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
    @location(3) shape: vec3f,
) -> HudOut {
    // As deep as a point a little nearer to the camera, so that a ring on a slope does not sink in.
    let to_eye = g.camera.xyz - position;
    let nearer = g.view_proj * vec4f(position + to_eye * min(0.1, 0.4 / max(length(to_eye), 0.001)), 1.0);
    let at = g.view_proj * vec4f(position, 1.0);
    return HudOut(vec4f(at.xy, nearer.z / nearer.w * at.w, at.w), uv, color, shape);
}

@fragment fn hud_fs(in: HudOut) -> @location(0) vec4f {
    let texel = textureSample(font_map, clamp_sampler, in.uv);
    var alpha = 1.0;
    if in.shape.x == 3.0 {
        return texel * in.color;
    } else if in.shape.x == 5.0 {
        // A picture cut round.
        let r = length(in.uv * 2.0 - 1.0);
        return vec4f(texel.rgb, saturate((1.0 - r) / in.shape.y)) * in.color;
    } else if in.shape.x == 4.0 {
        return vec4f(texel.rgb / max(texel.a, 0.001), texel.a) * in.color;
    } else if in.shape.x == 1.0 {
        alpha = texel.r;
    } else if in.shape.x == 0.0 {
        let r = length(in.uv);
        alpha = saturate((1.0 - r) / in.shape.y);
        if in.shape.z > 0.0 {
            alpha *= saturate((r - 1.0 + in.shape.z) / in.shape.y);
        }
    }
    return vec4f(in.color.rgb, in.color.a * alpha);
}
