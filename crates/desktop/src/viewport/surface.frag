in vec3 v_base;
in vec3 v_eye;
in vec3 v_normal;
in vec3 v_edge;
in vec3 v_bary;
in float v_scalar;
flat in int v_highlight;

uniform bool outline;
uniform bool wireframe;
uniform bool results;
uniform bool cap;
uniform vec4 cut;
uniform vec3 ghost;
uniform float pixels;
uniform float radius;
uniform float warp;
uniform vec3 palette[7];
out vec4 color;

float nearest(vec3 d) {
    return min(d.x, min(d.y, d.z));
}

float line(float d, float half_width) {
    return 1.0 - smoothstep(half_width * pixels - 0.6, half_width * pixels + 0.6, d);
}

const vec3 light = vec3(-0.405, 0.774, 0.486);

vec3 metal(vec3 n) {
    float sky = 0.42 + 0.42 * dot(n, light) + 0.1 * n.z + 0.05 * (v_eye.y / radius);
    float gloss = pow(max(0.0, dot(n, normalize(light + vec3(0, 0, 1)))), 28.0);
    vec3 steel = mix(vec3(0.31, 0.33, 0.36), vec3(0.93, 0.94, 0.95), clamp(sky, 0.0, 1.0));
    return steel + 0.1 * gloss;
}

vec3 contour(float t) {
    float x = clamp(t, 0.0, 1.0) * 6.0;
    int i = min(int(x), 5);
    return mix(palette[i], palette[i + 1], x - float(i));
}

void main() {
    vec3 dx = dFdx(v_bary);
    vec3 dy = dFdy(v_bary);
    vec3 d = v_bary * inversesqrt(max(dx * dx + dy * dy, vec3(1e-20)));
    vec3 flags = round(fwidth(v_edge) / max(fwidth(v_bary), vec3(1e-10)));
    vec3 kind = mod(flags, 4.0);
    // Only the inside half of a silhouette is covered by the rasterizer.
    vec3 coverage = d / max(kind, vec3(1.0));
    float feature = nearest(mix(vec3(1e6), coverage, greaterThan(kind, vec3(0.5))));
    // Join adjacent segments at a shared vertex, even when another
    // triangle covers the join. Convert barycentric offsets to pixels.
    bvec3 sharp = greaterThan(flags, vec3(3.0));
    if (any(sharp) && feature > 0.5) {
        mat2 to_screen = inverse(mat2(dx.xy, dy.xy));
        vec2 p = to_screen * v_bary.xy;
        vec3 end = vec3(length(p - to_screen[0]), length(p - to_screen[1]), length(p));
        feature = min(feature, nearest(mix(vec3(1e6), end * 0.74, sharp)));
    }
    vec3 face_normal = normalize(cross(dFdx(v_eye), dFdy(v_eye)));
    // Signed distance to the section plane in the undeformed part.
    float beyond = dot(v_base, cut.xyz) - cut.w;
    float rim = -beyond / max(fwidth(beyond), 1e-20);
    if (!cap && beyond > 0.0) {
        discard;
    }
    bool sectioned = !cap && dot(cut.xyz, cut.xyz) > 0.5;
    if (outline) {
        float alpha = 0.8 * line(feature, 0.72);
        color = vec4(ghost * alpha, alpha);
        return;
    }

    vec3 ink = vec3(0.11, 0.125, 0.15);
    if (cap) {
        // Section lining on a bare part, the field itself once solved.
        vec3 fill = vec3(0.93, 0.945, 0.965);
        if (results) {
            fill = contour(v_scalar);
        } else if (!wireframe) {
            float stripe = mod(gl_FragCoord.x + gl_FragCoord.y, 9.0 * pixels);
            float mark = line(min(stripe, 9.0 * pixels - stripe) * 0.7071, 0.45);
            fill = mix(fill, vec3(0.11, 0.34, 0.78), 0.6 * mark);
        }
        if (wireframe) {
            float density = smoothstep(0.5, 3.5, d.x + d.y + d.z);
            fill = mix(fill, ink, 0.55 * density * line(feature, 0.32));
        }
        color = vec4(fill, 1.0);
        return;
    }

    vec3 n = warp == 0.0 && dot(v_normal, v_normal) > 0.001 ? normalize(v_normal) : face_normal;
    // Light a field just enough to read the shape. Hue still matches the scale.
    vec3 fill = results
        ? contour(v_scalar) * min(1.0, 0.8 + 0.28 * max(0.0, 0.35 + 0.65 * dot(n, light)))
        : metal(n);
    if (v_highlight != 0 && !results) {
        vec3 accent = v_highlight == 2 ? vec3(0.145, 0.5, 0.98) : vec3(0.44, 0.72, 1.0);
        fill = mix(fill, accent, v_highlight == 2 ? 0.55 : 0.3);
    }
    if (wireframe) {
        // Fade subpixel wire lines as neighboring edges merge.
        float density = smoothstep(0.5, 3.5, d.x + d.y + d.z);
        fill = mix(fill, ink, 0.5 * density * line(nearest(d), 0.32));
    }
    if (v_highlight != 0) {
        // No single hue stands clear of every field color. A dark core with
        // a white halo does.
        vec3 core = results ? vec3(0.03, 0.04, 0.06) : vec3(0.03, 0.3, 0.8);
        if (v_highlight == 1 && !results) {
            core = vec3(0.04, 0.5, 0.92);
        }
        if (results) {
            fill = mix(fill, vec3(1.0), line(feature, v_highlight == 2 ? 1.8 : 1.4) * 0.85);
        }
        fill = mix(fill, core, line(feature, v_highlight == 2 ? 1.1 : 0.8));
    } else {
        fill = mix(fill, ink, (results ? 0.5 : 0.72) * line(feature, 0.58));
    }
    if (sectioned) {
        fill = mix(fill, ink, 0.85 * line(rim, 1.1));
    }
    color = vec4(fill, 1.0);
}
