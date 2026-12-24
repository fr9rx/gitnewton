// Liquid glass. Two things are drawn here:
//   - panels, which blur and bend a copy of what is behind them
//   - the tree, whose tubes and discs only bend the dotted ground they lie on
//
// Slots b0, b1, t2 and t3 belong to GPUI's renderer.

SamplerState linear_clamp: register(s1);

struct Quad {
    float4 position: SV_Position;
    nointerpolation uint id: TEXCOORD0;
    float2 at: TEXCOORD1;
};

float2 corner(uint vertex_id) {
    return float2(float(vertex_id & 1u), 0.5 * float(vertex_id & 2u));
}

float4 to_clip(float2 at, float2 size) {
    return float4(at / size * float2(2., -2.) + float2(-1., 1.), 0., 1.);
}

// ---------------------------------------------------------------- panels

cbuffer PanelPass: register(b2) {
    float2 pass_target_size;  // pixels of the texture being drawn into
    float2 pass_source_size;  // pixels of the texture being read, in window pixels
    float2 pass_direction;
    float2 pass_pad;
};

struct Panel {
    float4 rect;      // origin and size, window pixels
    float4 cell;      // where the copy lies in the backdrop texture, window pixels
    float4 copied;    // the part of the window that was copied
    float4 clip;      // origin and size
    float4 tint;
    float radius;
    float blur;
    float bevel;      // width of the bent edge
    float bend;       // how far the edge bends
    float saturation;
    float opacity;
    float shadow;
    float unit;       // window pixels per design pixel
};

StructuredBuffer<Panel> panels: register(t4);
Texture2D<float4> backdrop: register(t5);

Quad blur_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Panel panel = panels[id];
    Quad output;
    output.id = id;
    output.at = panel.cell.xy + corner(vertex_id) * panel.cell.zw;
    output.position = to_clip(output.at, pass_source_size);
    return output;
}

float4 blur_fragment(Quad input): SV_Target {
    Panel panel = panels[input.id];
    float2 low = panel.cell.xy + 0.5;
    float2 high = panel.cell.xy + panel.cell.zw - 0.5;
    float2 stride = pass_direction * max(panel.blur * 0.5, 0.01);
    float3 sum = 0.;
    float weight = 0.;
    [unroll] for (int i = -6; i <= 6; i++) {
        float w = exp(-float(i * i) / 8.);
        float2 at = clamp(input.at + stride * float(i), low, high);
        sum += backdrop.SampleLevel(linear_clamp, at / pass_source_size, 0.).rgb * w;
        weight += w;
    }
    return float4(sum / weight, 1.);
}

Quad panel_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Panel panel = panels[id];
    float2 reach = panel.shadow > 0. ? float2(60., 74.) * panel.unit : 1.;
    float2 low = max(panel.rect.xy - reach, panel.clip.xy);
    float2 high = min(panel.rect.xy + panel.rect.zw + reach, panel.clip.xy + panel.clip.zw);
    Quad output;
    output.id = id;
    output.at = lerp(low, max(low, high), corner(vertex_id));
    output.position = to_clip(output.at, pass_target_size);
    return output;
}

float rounded_box(float2 p, float2 half_size, float radius) {
    float2 q = abs(p) - half_size + radius;
    return length(max(q, 0.)) + min(max(q.x, q.y), 0.) - radius;
}

// The integral of a normal distribution, close enough for a shadow.
float2 soft_step(float2 x) {
    return 1. / (1. + exp(-1.7 * x));
}

float4 panel_fragment(Quad input): SV_Target {
    Panel panel = panels[input.id];
    float unit = panel.unit;
    float2 half_size = panel.rect.zw * 0.5;
    float2 p = input.at - panel.rect.xy - half_size;
    float d = rounded_box(p, half_size, panel.radius);
    float cover = saturate(0.5 - d);

    float2 s = p - float2(0., 14.) * unit;
    float2 fall = soft_step((half_size - abs(s)) / (18. * unit));
    float shade = panel.shadow * fall.x * fall.y * (1. - cover);
    if (cover <= 0.) {
        return float4(0., 0., 0., shade * panel.opacity);
    }

    // The way in from the nearest edge.
    float2 q = abs(p) - half_size + panel.radius;
    float2 n = q.x > 0. && q.y > 0. ? q / max(length(q), 1e-4)
             : q.x > q.y ? float2(1., 0.) : float2(0., 1.);
    float k = 1. - saturate(-d / panel.bevel);
    float2 at = input.at - sign(p) * n * k * k * panel.bend;
    float2 in_cell = clamp(at - panel.copied.xy, 1., max(panel.copied.zw - 1., 1.));
    float3 color = backdrop.SampleLevel(
        linear_clamp, (panel.cell.xy + in_cell) / pass_source_size, 0.).rgb;

    float grey = dot(color, float3(0.213, 0.715, 0.072));
    color = lerp(grey.xxx, color, panel.saturation);
    color = lerp(color, panel.tint.rgb, panel.tint.a);

    // Light caught by the rim: strong from above, weak from the left and below.
    float soft = max(unit, 0.6);
    float top = saturate(0.5 + rounded_box(p - float2(0., unit), half_size, panel.radius) / soft);
    float left = saturate(0.5 + rounded_box(p - float2(unit, 0.), half_size, panel.radius) / soft);
    float base = saturate(0.5 + rounded_box(p + float2(0., unit), half_size, panel.radius) / soft);
    color = lerp(color, 1., base * 0.2);
    color = lerp(color, 1., left * 0.18);
    color = lerp(color, 1., top * 0.55);

    return float4(color * cover, cover + shade) * panel.opacity;
}

// ------------------------------------------------------------------ tree
//
// Lengths are in tree units. `at` is a position in the tree, moved so that numbers
// stay small however long the history is.

struct Light {
    float2 entry;     // where the pointer touched the branch
    float front;      // how far the light has run
    float strength;
    float lit;        // 0 to 1: how much this branch stands out while others are dimmed
    float pulse;      // brightness of the running light itself
    float2 pad;
};

cbuffer TreePass: register(b3) {
    float2 tree_target_size;
    float2 tree_origin;       // window pixels
    float2 tree_size;
    float2 tree_pan;          // window pixels of the tree's origin
    float tree_scale;         // window pixels per tree unit
    float tree_dim;
    float2 tree_pad;
    Light tree_lights[2];
};

struct Tube {
    float2 from;
    float2 to;
    float radius;
    uint group;               // 0 to 2: tubes, 3: discs
    float2 lights;            // 1 where the tube belongs to that light's branch
};

struct Disc {
    float2 center;
    float up;                 // 0 to 1: pointed at
    float lit;
    float strength;
    float front;              // 0 to 1: how far the light has run around the rim
    float2 entry;             // direction the light came from
};

StructuredBuffer<Tube> tubes: register(t4);
StructuredBuffer<Disc> discs: register(t4);
Texture2D<float4> distances: register(t5);
Texture2D<float2> light_distances: register(t6);

static const float FAR = 999.;
static const float BEVEL = 7.;

float2 to_window(float2 at) { return at * tree_scale + tree_pan; }

// ---- distances: the smallest one wins, by blending

struct TubeInput {
    float4 position: SV_Position;
    nointerpolation uint id: TEXCOORD0;
    float2 at: TEXCOORD1;
};

TubeInput tube_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Tube tube = tubes[id];
    float reach = tube.radius + 20. + 4. / tree_scale;
    float2 low = min(tube.from, tube.to) - reach;
    float2 high = max(tube.from, tube.to) + reach;
    TubeInput output;
    output.id = id;
    output.at = lerp(low, high, corner(vertex_id));
    output.position = to_clip(to_window(output.at) - tree_origin, tree_size);
    return output;
}

struct Distances {
    float4 shapes: SV_Target0;
    float2 lights: SV_Target1;
};

Distances tube_fragment(TubeInput input) {
    Tube tube = tubes[input.id];
    float2 a = input.at - tube.from;
    float2 b = tube.to - tube.from;
    float along = saturate(dot(a, b) / max(dot(b, b), 1e-4));
    float d = length(a - b * along) - tube.radius;
    Distances output;
    output.shapes = float4(
        tube.group == 0u ? d : FAR,
        tube.group == 1u ? d : FAR,
        tube.group == 2u ? d : FAR,
        tube.group == 3u ? d : FAR);
    output.lights = float2(
        tube.lights.x > 0. ? d : FAR,
        tube.lights.y > 0. ? d : FAR);
    return output;
}

// ---- shading

float2 tree_uv(float2 at) { return (to_window(at) - tree_origin) / tree_size; }

float smooth_min(float a, float b) {
    float h = max(9. - abs(a - b), 0.) / 9.;
    return min(a, b) - h * h * 9. * 0.25;
}

float tube_distance(float4 shapes) {
    return smooth_min(smooth_min(shapes.x, shapes.y), shapes.z);
}

float tube_at(float2 at) {
    return tube_distance(distances.SampleLevel(linear_clamp, tree_uv(at), 0.));
}

// Which light, if any, the nearest branch belongs to.
float2 owner(float2 at, float nearest) {
    float2 d = light_distances.SampleLevel(linear_clamp, tree_uv(at), 0.);
    return float2(d.x <= nearest + 0.3, d.y <= nearest + 0.3 && d.x > nearest + 0.3);
}

float fade_of(float lit) { return 1. - 0.75 * tree_dim * (1. - lit); }

float3 ground(float2 at) {
    float2 cell = at - 26. * floor(at / 26.) - 13.;
    float pixel = 1. / tree_scale;
    float dotted = 1. - smoothstep(1.7 - pixel, 1.7 + pixel, length(cell));
    return float3(0.098, 0.106, 0.122) + float3(0.27, 0.29, 0.33) * dotted;
}

// Light on a bevelled edge: bright towards the lamp, a softer answer on the far side.
float shine(float2 n, float k) {
    float a = dot(n, normalize(float2(-0.5, -0.86)));
    return smoothstep(0.25, 0.95, k)
         * (0.16 + 0.7 * pow(max(a, 0.), 1.6) + 0.42 * pow(max(-a, 0.), 2.2));
}

float band(float at, float center) {
    float x = (at - center) / 0.1;
    return exp(-x * x);
}

// Newton's prism. The same narrow band of white light, moved further into the bevel the
// more a colour is bent: red least, violet most. `inside` is 0 at the edge of the glass
// and 1 where the bevel ends.
float3 split_light(float inside) {
    float violet = band(inside, 0.54);
    return float3(
        band(inside, 0.09) + 0.4 * violet,
        band(inside, 0.24),
        band(inside, 0.4) + 0.6 * violet);
}

struct TreeInput {
    float4 position: SV_Position;
    float2 at: TEXCOORD0;
};

TreeInput tree_vertex(uint vertex_id: SV_VertexID) {
    float2 window_at = tree_origin + corner(vertex_id) * tree_size;
    TreeInput output;
    output.at = (window_at - tree_pan) / tree_scale;
    output.position = to_clip(window_at, tree_target_size);
    return output;
}

float4 tree_fragment(TreeInput input): SV_Target {
    float2 at = input.at;
    float pixel = 1. / tree_scale;

    // The ground, with a soft shadow falling down and to the right.
    float2 shadow_at = at - float2(5., 10.);
    float4 above = distances.SampleLevel(linear_clamp, tree_uv(shadow_at), 0.);
    float shadow_tube = tube_distance(above);
    float shadow = 1. - smoothstep(-6., 13., min(shadow_tube, above.w));
    float2 lits = float2(tree_lights[0].lit, tree_lights[1].lit);
    if (shadow > 0. && tree_dim > 0.) {
        shadow *= fade_of(dot(owner(shadow_at, shadow_tube), lits));
    }
    float3 color = ground(at) * (1. - 0.5 * shadow);

    float d = tube_at(at);
    if (d > 2. * pixel) {
        return float4(color, 1.);
    }

    float2 e = float2(max(1.2, pixel), 0.);
    float2 n = float2(tube_at(at + e.xy) - tube_at(at - e.xy),
                      tube_at(at + e.yx) - tube_at(at - e.yx));
    n = normalize(n + 1e-5);
    float inside = saturate(-d / BEVEL);
    float k = 1. - inside;
    float bend = k * k * 12.;
    float3 behind = float3(ground(at - n * bend * 0.8).r,
                           ground(at - n * bend).g,
                           ground(at - n * bend * 1.2).b);

    // Compared without the rounded corners, which belong to two branches at once.
    float4 here = distances.SampleLevel(linear_clamp, tree_uv(at), 0.);
    float2 owned = owner(at, min(min(here.x, here.y), here.z));
    float lit = dot(owned, lits);
    float3 newton = 0.;
    float strength = 0.;
    float pulse = 0.;
    [unroll] for (int i = 0; i < 2; i++) {
        Light light = tree_lights[i];
        float2 way = abs(at - light.entry);
        float run = way.x + way.y;
        float reached = 1. - smoothstep(light.front - 70., light.front, run);
        strength += owned[i] * light.strength * reached;
        float head = (run - light.front + 35.) / 30.;
        pulse += owned[i] * light.pulse * exp(-head * head);
    }
    float facing = abs(dot(n, normalize(float2(-0.5, -0.86))));
    newton = split_light(inside) * strength * (0.62 + 0.38 * facing);
    // White light in the clear middle, only while it is running.
    newton += pulse * 0.5 * smoothstep(0.5, 1., inside);

    float3 glass = behind * 1.1 + 0.085 + 0.05 * lit + shine(n, k) * (1. - 0.55 * strength) + newton;
    float3 shown = lerp(color, glass, fade_of(lit));
    return float4(lerp(color, shown, 1. - smoothstep(-pixel, pixel, d)), 1.);
}

// ---- discs: flat panes with a thin bevelled edge

struct DiscInput {
    float4 position: SV_Position;
    nointerpolation uint id: TEXCOORD0;
    float2 at: TEXCOORD1;
};

DiscInput disc_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Disc disc = discs[id];
    float reach = 28. + 4. * disc.up + 2. / tree_scale + 30. * disc.up;
    DiscInput output;
    output.id = id;
    output.at = disc.center + (corner(vertex_id) * 2. - 1.) * reach;
    output.position = to_clip(to_window(output.at), tree_target_size);
    return output;
}

float4 disc_fragment(DiscInput input): SV_Target {
    Disc disc = discs[input.id];
    float pixel = 1. / tree_scale;
    float2 from_center = input.at - disc.center;
    float away = length(from_center);
    float d = away - 28. - 4. * disc.up;
    float cover = 1. - smoothstep(-pixel, pixel, d);
    float glow = disc.up * exp(-max(d, 0.) / 6.) * 0.13 * (1. - cover);
    if (cover <= 0.) {
        return float4(glow.xxx, 0.);
    }

    float2 n = from_center / max(away, 1e-4);
    float inside = saturate(-d / BEVEL);
    float k = 1. - inside;
    float bend = k * k * 20.;
    float3 behind = float3(ground(input.at - n * bend * 0.86).r,
                           ground(input.at - n * bend).g,
                           ground(input.at - n * bend * 1.14).b);

    // The light runs both ways around the rim from where it came in.
    float turned = acos(clamp(dot(n, disc.entry), -1., 1.)) / 3.14159;
    float reached = 1. - smoothstep(disc.front * 1.25 - 0.25, disc.front * 1.25, turned);
    float strength = disc.strength * reached;
    float facing = abs(dot(n, normalize(float2(-0.5, -0.86))));
    float3 newton = split_light(inside) * strength * (0.68 + 0.32 * facing);

    float3 glass = behind * 0.95 + 0.15 + 0.09 * disc.up + 0.05 * disc.lit
                 + (shine(n, k) * 1.1 + 0.1 * smoothstep(0.55, 1., k)) * (1. - 0.55 * strength)
                 + newton;
    float3 color = lerp(ground(input.at) * 0.8, glass, fade_of(disc.lit));
    return float4(saturate(color) * cover + glow, cover);
}
