in vec3 position;
in vec3 motion;
in vec4 normal;
in vec4 neighbor;
in uint face;
in float value;

uniform mat4 clip;
uniform mat3 rotation;
uniform float warp;
uniform int selected;
uniform int hovered;
uniform bool outline;
uniform bool cap;

out vec3 v_base;
out vec3 v_eye;
out vec3 v_normal;
out vec3 v_edge;
out vec3 v_bary;
out float v_scalar;
flat out int v_highlight;

void main() {
    vec3 point = position + warp * motion;
    gl_Position = clip * vec4(point, 1.0);
    v_base = position;
    v_eye = rotation * point;
    v_normal = rotation * normal.xyz;
    v_scalar = value;
    v_highlight = cap ? 0 : int(face) == selected ? 2 : (int(face) == hovered ? 1 : 0);

    // Each barycentric coordinate measures distance from the opposite edge.
    // Encode crease / silhouette by slope. Testing the sign of a value
    // interpolated down to zero would cause stray lines on dense meshes.
    bool silhouette = !cap && warp == 0.0 && (rotation * neighbor.xyz).z <= 0.0;
    bool highlight = v_highlight != 0 && !outline;
    bool boundary = neighbor.w > 0.0 || (neighbor.w < 0.0 && highlight);
    v_bary = vec3(0.0);
    v_bary[gl_VertexID % 3] = 1.0;
    // A triangle can touch a join without sharing the edge itself.
    bool endpoint = normal.w > 0.0 || (normal.w < 0.0 && highlight);
    v_edge = v_bary * ((silhouette ? 2.0 : float(boundary)) + 4.0 * float(endpoint));
}
