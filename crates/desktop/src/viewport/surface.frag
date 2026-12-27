in vec3 v_eye;
in vec3 v_normal;
in vec3 v_edge;
in vec3 v_bary;
in float v_scalar;
flat in int v_highlight;

uniform bool outline;
uniform bool wireframe;
uniform bool results;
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

vec3 metal(vec3 n) {
    vec3 light = normalize(vec3(-0.45, 0.86, 0.54));
    float sky = 0.4 + 0.42 * dot(n, light) + 0.1 * n.z + 0.065 * (v_eye.y / radius);
    float gloss = pow(max(0.0, dot(n, normalize(light + vec3(0, 0, 1)))), 28.0);
    vec3 steel = mix(vec3(0.235, 0.332, 0.468), vec3(0.912, 0.963, 1.0), clamp(sky, 0.0, 1.0));
    return steel + 0.15 * gloss;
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
    if (outline) {
        float alpha = 0.72 * line(feature, 0.78);
        color = vec4(vec3(0.36, 0.41, 0.47) * alpha, alpha);
        return;
    }

    vec3 face_normal = normalize(cross(dFdx(v_eye), dFdy(v_eye)));
    vec3 n = warp == 0.0 && dot(v_normal, v_normal) > 0.001 ? normalize(v_normal) : face_normal;
    vec3 fill = results ? contour(v_scalar) : metal(n);
    vec3 ink = vec3(0.105, 0.18, 0.27);
    if (v_highlight != 0 && !results) {
        vec3 accent = v_highlight == 2 ? vec3(0.145, 0.55, 0.98) : vec3(0.44, 0.76, 1.0);
        fill = mix(fill, accent, v_highlight == 2 ? 0.59 : 0.36);
    }
    if (wireframe) {
        // Fade subpixel wire lines as neighboring edges merge.
        float density = smoothstep(0.5, 3.5, d.x + d.y + d.z);
        fill = mix(fill, ink, 0.5 * density * line(nearest(d), 0.32));
    }
    if (v_highlight != 0) {
        ink = v_highlight == 2 ? vec3(0.03, 0.32, 0.83) : vec3(0.04, 0.54, 0.92);
        fill = mix(fill, vec3(1.0), line(feature, 1.52) * 0.72);
        fill = mix(fill, ink, line(feature, 1.03));
    } else {
        fill = mix(fill, ink, (results ? 0.47 : 0.67) * line(feature, 0.58));
    }
    color = vec4(fill, 1.0);
}
