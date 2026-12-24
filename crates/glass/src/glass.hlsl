// Two things are drawn here:
//   - panels of liquid glass, which blur and bend a copy of what is behind them
//   - the branch tree, with flat lines and points on a dotted ground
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
    float3 color;             // of the branch
    float lit;                // 0 to 1: how much the branch stands out
};

cbuffer TreePass: register(b3) {
    float2 tree_target_size;
    float2 tree_origin;       // window pixels
    float2 tree_size;
    float2 tree_pan;          // window pixels of the tree's origin
    float tree_scale;         // window pixels per tree unit
    float tree_dim;           // 0 to 1: how much unlit branches step back
    float2 tree_pad;
    Light tree_lights[2];
    float line_width;
    float line_width_lit;
    float point_radius;       // to the middle of the ring
    float point_ring;         // width of the ring
};

struct Line {
    float2 from;
    float2 to;
    float2 lights;            // 1 where the line belongs to that light's branch
    float2 pad;
};

struct Disc {
    float2 center;
    float up;                 // 0 to 1: pointed at
    float lit;
    float3 color;
    float pad;
};

StructuredBuffer<Line> lines: register(t4);
StructuredBuffer<Disc> discs: register(t4);
Texture2D<float4> distances: register(t5);

static const float FAR = 999.;
static const float3 GROUND = float3(0.098, 0.106, 0.122);
static const float3 LINE = float3(0.91, 0.918, 0.902);

float2 to_window(float2 at) { return at * tree_scale + tree_pan; }

// How much of a pixel lies inside a shape, from the distance to its edge.
float cover_of(float d) { return saturate(0.5 - d * tree_scale); }

float fade_of(float lit) { return 1. - 0.7 * tree_dim * (1. - lit); }

// ---- distances to the middle of the nearest line: the smallest one wins, by blending.
// Pieces of a line overlap where they meet, and this way no overlap shows.

Quad line_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Line piece = lines[id];
    float reach = line_width_lit * 0.5 + 2. / tree_scale;
    float2 low = min(piece.from, piece.to) - reach;
    float2 high = max(piece.from, piece.to) + reach;
    Quad output;
    output.id = id;
    output.at = lerp(low, high, corner(vertex_id));
    output.position = to_clip(to_window(output.at) - tree_origin, tree_size);
    return output;
}

// Any line, a line of the first light's branch, and one of the second's.
float4 line_fragment(Quad input): SV_Target {
    Line piece = lines[input.id];
    float2 a = input.at - piece.from;
    float2 b = piece.to - piece.from;
    float along = saturate(dot(a, b) / max(dot(b, b), 1e-4));
    float d = length(a - b * along);
    return float4(d, piece.lights.x > 0. ? d : FAR, piece.lights.y > 0. ? d : FAR, FAR);
}

// ---- the ground with the lines on it

float3 ground(float2 at) {
    float2 cell = at - 26. * floor(at / 26.) - 13.;
    float pixel = 1. / tree_scale;
    float dotted = 1. - smoothstep(1.7 - pixel, 1.7 + pixel, length(cell));
    return GROUND + float3(0.27, 0.29, 0.33) * dotted;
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
    float2 uv = (input.position.xy - tree_origin) / tree_size;
    float3 d = distances.SampleLevel(linear_clamp, uv, 0.).xyz;
    float3 color = ground(input.at);
    color = lerp(color, LINE, cover_of(d.x - line_width * 0.5) * fade_of(0.));
    // A lit branch lies on top, wider and in its own colour.
    [unroll] for (int i = 0; i < 2; i++) {
        Light light = tree_lights[i];
        float width = lerp(line_width, line_width_lit, light.lit);
        float cover = cover_of((i == 0 ? d.y : d.z) - width * 0.5);
        color = lerp(color, lerp(LINE, light.color, light.lit), cover * fade_of(light.lit));
    }
    return float4(color, 1.);
}

// ---- points: filled with their branch's colour, with a ring

Quad disc_vertex(uint vertex_id: SV_VertexID, uint id: SV_InstanceID) {
    Disc disc = discs[id];
    float reach = point_radius * (1.2 + 0.5 * disc.up) + point_ring + 2. / tree_scale;
    Quad output;
    output.id = id;
    output.at = disc.center + (corner(vertex_id) * 2. - 1.) * reach;
    output.position = to_clip(to_window(output.at), tree_target_size);
    return output;
}

float4 disc_fragment(Quad input): SV_Target {
    Disc disc = discs[input.id];
    float grown = 1. + 0.14 * disc.up;
    float away = length(input.at - disc.center);
    float ring = point_ring * 0.5 * grown;
    float radius = point_radius * grown;

    // Mixed with the ground instead of drawn see-through, or the line would show inside.
    float fade = fade_of(disc.lit);
    float3 fill = lerp(GROUND, disc.color, fade);
    float3 edge = lerp(GROUND, lerp(LINE, 1., disc.up), fade);
    float3 color = lerp(edge, fill, cover_of(away - radius + ring));
    float cover = cover_of(away - radius - ring);

    float halo = 0.35 * disc.up * cover_of(away - point_radius * (1. + 0.5 * disc.up));
    float alpha = cover + halo * (1. - cover);
    return float4(color * cover + disc.color * halo * (1. - cover), alpha);
}
