extends Node
## Pinch detection from OpenXR hand tracking (thumb tip near index tip). It reports a gesture and where it happened;
## what a gesture MEANS is decided by the caller, and nothing here talks to the Core.

signal pinch_started(hand: String, position: Vector3)
signal pinch_ended(hand: String)

const PINCH_ON := 0.025
const PINCH_OFF := 0.04
const TRACKERS := {"left": "/user/hand_tracker/left", "right": "/user/hand_tracker/right"}

var _pinching := {"left": false, "right": false}


func _process(_delta: float) -> void:
	for hand: String in TRACKERS:
		var tracker := XRServer.get_tracker(TRACKERS[hand]) as XRHandTracker
		if tracker == null or not tracker.has_tracking_data:
			if _pinching[hand]:
				_pinching[hand] = false
				pinch_ended.emit(hand)
			continue
		var thumb := tracker.get_hand_joint_transform(XRHandTracker.HAND_JOINT_THUMB_TIP).origin
		var index := tracker.get_hand_joint_transform(XRHandTracker.HAND_JOINT_INDEX_FINGER_TIP).origin
		var d := thumb.distance_to(index)
		if not _pinching[hand] and d < PINCH_ON:
			_pinching[hand] = true
			pinch_started.emit(hand, (thumb + index) * 0.5)
		elif _pinching[hand] and d > PINCH_OFF:
			_pinching[hand] = false
			pinch_ended.emit(hand)
