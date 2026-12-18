// The holographic core: a fresnel shell, a bright centre and a slow pulse. Same palette idea as the macOS and Windows
// clients (cyan on dark); the state only changes tint, pulse speed and brightness.
shader_type spatial;
render_mode blend_add, unshaded, cull_back, depth_draw_never;

uniform vec4 tint : source_color = vec4(0.25, 0.78, 0.96, 1.0);
uniform float pulse_speed = 0.8;
uniform float brightness = 1.0;

void fragment() {
	float fresnel = pow(1.0 - clamp(dot(normalize(NORMAL), normalize(VIEW)), 0.0, 1.0), 2.5);
	float pulse = 0.75 + 0.25 * sin(TIME * pulse_speed * 6.2831);
	float core = smoothstep(0.9, 0.0, length(UV - vec2(0.5)) * 2.0);
	ALBEDO = tint.rgb * (fresnel * 1.6 + core * 0.5) * pulse * brightness;
	ALPHA = clamp(fresnel + core * 0.4, 0.0, 1.0) * brightness;
}
