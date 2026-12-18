extends Node3D
## The holographic core. It shows a state it is GIVEN; it never decides one. With no Core connected the state is "offline".
## The eleven states are the ones the macOS and Windows clients derive from the Core's reported facts.

const STYLE := {
	"standby": {"tint": Color(0.25, 0.78, 0.96), "pulse": 0.5, "bright": 1.0},
	"listening": {"tint": Color(0.35, 0.9, 1.0), "pulse": 1.2, "bright": 1.2},
	"thinking": {"tint": Color(0.45, 0.65, 1.0), "pulse": 1.8, "bright": 1.1},
	"speaking": {"tint": Color(0.3, 0.95, 0.9), "pulse": 1.4, "bright": 1.3},
	"executing": {"tint": Color(0.5, 0.85, 1.0), "pulse": 2.2, "bright": 1.2},
	"awaitingApproval": {"tint": Color(0.96, 0.69, 0.23), "pulse": 1.0, "bright": 1.1},
	"degraded": {"tint": Color(0.96, 0.69, 0.23), "pulse": 0.6, "bright": 0.8},
	"suspended": {"tint": Color(0.5, 0.55, 0.6), "pulse": 0.2, "bright": 0.5},
	"securityAlert": {"tint": Color(1.0, 0.36, 0.36), "pulse": 2.5, "bright": 1.3},
	"error": {"tint": Color(1.0, 0.36, 0.36), "pulse": 0.9, "bright": 1.0},
	"offline": {"tint": Color(0.4, 0.45, 0.5), "pulse": 0.15, "bright": 0.45},
}

var _material := ShaderMaterial.new()
var _state := "offline"
var _tint := Color(0.4, 0.45, 0.5)
var _pulse := 0.15
var _bright := 0.45


func _ready() -> void:
	_material.shader = load("res://shaders/orb.gdshader")
	var mesh := SphereMesh.new()
	mesh.radius = 0.12
	mesh.height = 0.24
	var shell := MeshInstance3D.new()
	shell.mesh = mesh
	shell.material_override = _material
	add_child(shell)
	set_state("offline")


func set_state(state: String) -> void:
	_state = state if STYLE.has(state) else "offline"


func state() -> String:
	return _state


func _process(delta: float) -> void:
	# Smoothed so a state change reads as a change of mood, not a flash.
	var s: Dictionary = STYLE[_state]
	var k := clampf(delta * 4.0, 0.0, 1.0)
	_tint = _tint.lerp(s["tint"], k)
	_pulse = lerpf(_pulse, s["pulse"], k)
	_bright = lerpf(_bright, s["bright"], k)
	_material.set_shader_parameter("tint", _tint)
	_material.set_shader_parameter("pulse_speed", _pulse)
	_material.set_shader_parameter("brightness", _bright)
	rotate_y(delta * 0.15)
