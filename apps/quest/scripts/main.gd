extends Node3D
## JARVIS for Quest 3, first slice: the holographic core in the room (passthrough) and hand tracking.
## Honest status: nothing here connects to the Core yet (ADR-043), so the core shows "offline" and the panel says so.

var _orb: Node3D
var _label: Label3D


func _ready() -> void:
	var xr := XRServer.find_interface("OpenXR")
	if xr != null and xr.is_initialized():
		get_viewport().use_xr = true
		if xr.has_method("is_passthrough_supported") and xr.is_passthrough_supported():
			xr.start_passthrough()
	else:
		push_warning("OpenXR is not available: running as a flat window")

	var origin := XROrigin3D.new()
	origin.add_child(XRCamera3D.new())
	add_child(origin)

	_orb = Node3D.new()
	_orb.set_script(load("res://scripts/core_orb.gd"))
	_orb.position = Vector3(0, 1.4, -1.0)
	add_child(_orb)

	_label = Label3D.new()
	_label.text = "JARVIS\nNon collegato al Core"
	_label.font_size = 48
	_label.pixel_size = 0.0007
	_label.modulate = Color(0.25, 0.78, 0.96)
	_label.position = Vector3(0, 1.1, -1.0)
	add_child(_label)

	var hands := Node.new()
	hands.set_script(load("res://scripts/hand_input.gd"))
	add_child(hands)
	hands.connect("pinch_started", _on_pinch)


func _on_pinch(hand: String, position: Vector3) -> void:
	# A pinch near the core wakes it visually only; no approval or command is sent anywhere (see ADR-043).
	if position.distance_to(_orb.global_position) < 0.35:
		_orb.set_state("listening" if _orb.state() != "listening" else "offline")
