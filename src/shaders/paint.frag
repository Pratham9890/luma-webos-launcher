uniform sampler2D u_texture;
uniform float u_aa;
uniform vec4 u_edge_fade;
varying PAINT_PRECISION vec2 v_uv;
varying PAINT_PRECISION vec4 v_color;
varying PAINT_PRECISION vec4 v_shape;
varying PAINT_PRECISION vec2 v_params;
varying PAINT_PRECISION float v_logical_y;
varying PAINT_PRECISION float v_logical_x;
uniform vec4 u_round_clip;
uniform float u_round_radius;
float round_coverage() {
    if (u_round_clip.z <= 0.0) return 1.0;
    vec2 half_size = u_round_clip.zw * 0.5;
    vec2 p = vec2(v_logical_x, v_logical_y) - u_round_clip.xy - half_size;
    vec2 q = abs(p) - half_size + vec2(u_round_radius);
    float inner = max(q.x, q.y);
    // An AA width inside every edge and corner the mask is fully 1.
    if (inner <= -1.0) return 1.0;
    float d = length(max(q, vec2(0.0))) + min(inner, 0.0) - u_round_radius;
    return 1.0 - smoothstep(-1.0, 0.0, d);
}
float edge_coverage() {
    float rc = round_coverage();
    if (u_edge_fade.y <= u_edge_fade.x) return rc;
    // Between the two fade bands the mask is exactly 1.
    if (u_edge_fade.y <= u_edge_fade.z &&
        v_logical_y >= u_edge_fade.y && v_logical_y <= u_edge_fade.z) return rc;
    return rc * smoothstep(u_edge_fade.x, u_edge_fade.y, v_logical_y) *
        (1.0 - smoothstep(u_edge_fade.z, u_edge_fade.w, v_logical_y));
}
void main() {
    if (v_params.x < -1.5) {
        // Baked text and icons: premultiplied, so their edges blend cleanly.
        vec4 baked = texture2D(u_texture, v_uv);
        baked.rgb /= max(baked.a, 0.001);
        gl_FragColor = baked * v_color * vec4(1.0, 1.0, 1.0, edge_coverage());
        return;
    }
    if (v_params.x < 0.0) {
        gl_FragColor = texture2D(u_texture, v_uv) * v_color * vec4(1.0, 1.0, 1.0, edge_coverage());
        return;
    }
    float blur = max(-v_params.y, 0.0);
    vec2 half_size = v_shape.zw - vec2(blur);
    float radius = min(v_params.x, min(half_size.x, half_size.y));
    vec2 q = abs(v_shape.xy) - half_size + vec2(radius);
    float inner = max(q.x, q.y);
    // Interior fast path: away from every edge and corner the coverage of a
    // fill or shadow is exactly 1, so skip length() and smoothstep.
    if (v_params.y <= 0.0 && inner <= min(0.0, radius - u_aa)) {
        gl_FragColor = texture2D(u_texture, v_uv) * v_color * vec4(1.0, 1.0, 1.0, edge_coverage());
        return;
    }
    float d = inner <= 0.0
        ? inner - radius
        : length(max(q, vec2(0.0))) - radius;
    float alpha;
    if (blur > 0.0) {
        if (d <= -blur) {
            alpha = 1.0;
        } else if (d >= blur) {
            alpha = 0.0;
        } else {
            alpha = 1.0 - smoothstep(-blur, blur, d);
        }
    } else {
        float fill = 1.0 - smoothstep(-u_aa, 0.0, d);
        if (v_params.y > 0.0) {
            fill *= smoothstep(-v_params.y - u_aa, -v_params.y, d);
        }
        alpha = fill;
    }
    gl_FragColor = texture2D(u_texture, v_uv) * v_color * vec4(1.0, 1.0, 1.0, alpha * edge_coverage());
}
