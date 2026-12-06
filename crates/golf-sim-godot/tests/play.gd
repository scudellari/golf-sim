extends SceneTree
## Plays hole 1 of the test course through GolfSession at Easy with on-time presses, keeping the
## last two strokes' traces and keeping none, then opens a round and the range. Prints one
## `result` line of JSON and quits 0, or prints `failed: <why>` and quits 1.

const ADDRESS := 0
const WATCH := 2
const HOLE_DONE := 4
const SWING_PRESS := 14
const IMPACT := 1
const STEP_USEC := 50_000
const MAX_STROKES := 12
const VIEW_CALLS := 50
const PLAYS := 3


func _init() -> void:
	var course := GolfCourse.open(OS.get_cmdline_user_args()[0])
	# Typed, as a game's settings code may hold it: the binding must take it as it is.
	var profile: Dictionary[String, Variant] = {
		"format": "links-lab-profile", "version": 1, "settings": {"info_level": 0}}
	var kept := {}
	var bare := {}
	# Alternate the two and keep each one's fastest play, so neither pays for the first run alone.
	for k in PLAYS:
		for traces: int in [0, 2]:
			var played := _play(GolfSession.open_hole(course, 1, "middle", null, 1, profile, traces))
			if played.has("failed"):
				print("failed: ", played["failed"])
				quit(1)
				return
			var best := kept if traces > 0 else bare
			if best.is_empty() or played["stroke_usec"] < best["stroke_usec"]:
				best.merge(played, true)
	var session: GolfSession = kept["session"]
	var resumed := GolfSession.resume(course, session.record(), 2, profile, 0)
	var command: Dictionary[String, int] = {"kind": 999, "time_usec": 5}
	var refused := session.handle(command)
	var round := GolfSession.open_round(course, 1, "middle", {})
	var range := GolfSession.open_range(1, {})
	var styled := profile.duplicate()
	styled["swing_setup"] = '{"calibrations":{"rolled_chord/mouse":"{\\"extra\\":{},\\"pointer\\":0,\\"px_per_unit\\":400.0,\\"swings\\":5}"},"forgiveness":"Club","format":"swing-setup/1","guide":false,"pointer":"Mouse","style":"rolled_chord","style_putts":true}'
	var styled_hole := GolfSession.open_hole(course, 1, "middle", null, 1, styled, 0)
	var pin: Vector3 = session.view(0)["hole"]["pin"]
	var tail := GolfSession.log_tail(20)
	var last := session.traces(1)
	var result := {
		"strokes": kept["strokes"],
		"bare_strokes": bare["strokes"],
		"traces": session.traces(3).size(),
		"bare_traces": bare["session"].traces(3).size(),
		"trace_phases": last[0].get("phases", []).size() if not last.is_empty() else 0,
		"impact_logged": Array(tail).any(func(line: String) -> bool: return "Impact" in line),
		"view_usec": maxf(kept["view_usec"], _view_cost(round, 0) if round != null else 0.0),
		"stroke_usec": kept["stroke_usec"],
		"bare_stroke_usec": bare["stroke_usec"],
		"record_bytes": session.record().size(),
		"resumed_strokes": resumed.view(0)["hole"]["strokes"] if resumed != null else -1,
		"refused_kind": refused[0]["kind"] if refused.size() == 1 else -1,
		"refused_text": refused[0].get("text", "") if refused.size() == 1 else "",
		"result_samples": session.last_result()["positions"].size(),
		"doubles": _doubles(session.last_result()),
		"exact": _exact(course, profile),
		"swing_setup": bytes_to_var(styled_hole.record().slice(12)).get("swing_setup", "") if styled_hole != null else "",
		"scheme": _scheme(course, profile),
		"observed": session.observe() != null,
		"commit": GolfSession.versions().get("commit", ""),
		"round_columns": round.view(0)["round"]["columns"].size() if round != null else -1,
		"range_stations": range.layout()["stations"].size() if range != null else -1,
		"hud_mode": session.view(0)["stroke"]["hud"]["mode"],
		"revision": course.revision(),
		"height_at_pin": course.height_at(pin),
		"material_index_at_pin": course.material_index_at(Vector2(pin.x, pin.z)),
		"zone_at_pin": course.zone_at(pin),
		"ray_down": course.ray_hit(pin + Vector3(0, 30, 0), Vector3.DOWN, -1.0),
		"payload_bytes": course.payload().size(),
	}
	print("result ", JSON.stringify(result))
	quit(0)


func _play(session: GolfSession) -> Dictionary:
	if session == null:
		return {"failed": "the hole did not open"}
	var now := 1_000_000
	var stroke_usec := 0
	var view_usec := 0.0
	var strokes := 0
	var view := session.view(now)
	while view["stroke"]["phase"] != HOLE_DONE:
		if strokes == MAX_STROKES:
			return {"failed": "not holed in %d strokes" % MAX_STROKES}
		while view["planning"] or view["stroke"]["phase"] != ADDRESS:
			if view["stroke"]["phase"] != ADDRESS:
				return {"failed": "phase %d at address" % view["stroke"]["phase"]}
			now += STEP_USEC
			session.advance(now)
			view = session.view(now)
		view_usec = maxf(view_usec, _view_cost(session, now))
		_press(session, now)
		var meter: Dictionary = session.view(now)["stroke"]["meter"]
		var top := now + roundi(meter["target_power"] / meter["meter_rate_per_s"] * 1e6)
		_press(session, top)
		meter = session.view(top)["stroke"]["meter"]
		var impact := top + roundi(meter["ring_s"] * 1e6)
		var started := Time.get_ticks_usec()
		var events := _press(session, impact)
		stroke_usec += Time.get_ticks_usec() - started
		if not events.any(func(e: Dictionary) -> bool: return e["kind"] == IMPACT):
			return {"failed": "no impact at stroke %d: %s" % [strokes + 1, events]}
		strokes += 1
		now = impact
		view = session.view(now)
		var watched := false
		while view["stroke"]["phase"] == WATCH:
			if not watched:
				view_usec = maxf(view_usec, _view_cost(session, now + 500_000))
				watched = true
			now += STEP_USEC
			session.advance(now)
			view = session.view(now)
	return {"session": session, "strokes": strokes, "view_usec": view_usec, "stroke_usec": stroke_usec}


## The mean cost of view() at `now`.
func _view_cost(session: GolfSession, now: int) -> float:
	var started := Time.get_ticks_usec()
	for k in VIEW_CALLS:
		session.view(now)
	return float(Time.get_ticks_usec() - started) / VIEW_CALLS


func _press(session: GolfSession, usec: int) -> Array:
	var command: Dictionary[String, int] = {"kind": SWING_PRESS, "time_usec": usec}
	return session.handle(command)


## The playback's doubles against its single-precision points: each double narrows to its point,
## and some carry digits a float cannot.
func _doubles(shot: Dictionary) -> Dictionary:
	var points: PackedVector3Array = shot["positions"]
	var xyz: PackedFloat64Array = shot["positions_xyz"]
	var narrows := xyz.size() == 3 * points.size()
	var finer := false
	for i in points.size():
		var point := Vector3(xyz[3 * i], xyz[3 * i + 1], xyz[3 * i + 2])
		narrows = narrows and point == points[i]
		for k in 3:
			finer = finer or float(points[i][k]) != xyz[3 * i + k]
	for kind: String in ["events", "touchdowns"]:
		for each: Dictionary in shot[kind]:
			var p: PackedFloat64Array = each["position_xyz"]
			narrows = narrows and p.size() == 3 and Vector3(p[0], p[1], p[2]) == each["position"]
	return {"narrows": narrows, "finer": finer, "interval": shot["sample_interval_s"]}


## A scheme stroke from the first address with the first tape the reference played on this hole,
## a tape that is not one refused, the record replayed, and the same tape planned at a partial
## swing length launched slower.
func _scheme(course: GolfCourse, profile: Dictionary) -> Dictionary:
	var path := OS.get_cmdline_user_args()[0].path_join("../../records/scheme_holes/fixture.bin")
	var fixture: Dictionary = bytes_to_var(FileAccess.get_file_as_bytes(path).slice(12))
	var record: PackedByteArray = fixture["cases"][0]["output"]["record"]
	var entry: Dictionary = bytes_to_var(record.slice(12))["entries"][0]
	var tape: Dictionary = entry["swing"]["tape"]
	var session := GolfSession.open_hole(course, 1, "middle", null, 1, profile, 0)
	var t: int = tape["start_usec"]
	var refused := session.stroke_scheme(t, entry["club_id"], entry["aim"], {"format": "none"}, null)
	var played := session.stroke_scheme(t, entry["club_id"], entry["aim"], tape, entry["swing"].get("guide"))
	var resumed := GolfSession.resume(course, session.record(), 0, profile, 0)
	var full: Vector3 = session.last_result()["launch"]["velocity"]
	var partial: Dictionary = tape.duplicate(true)
	partial["spec"]["swing_length"] = 0.6
	var short := GolfSession.open_hole(course, 1, "middle", null, 1, profile, 0)
	short.stroke_scheme(t, entry["club_id"], entry["aim"], partial, entry["swing"].get("guide"))
	var shorter: Vector3 = short.last_result()["launch"]["velocity"]
	session.advance(t + 60_000_000)
	return {
		"partial_slower": shorter.length() < 0.9 * full.length(),
		"kinds": played.map(func(event: Dictionary) -> int: return event["kind"]),
		"strokes": session.view(t + 60_000_000)["hole"]["strokes"],
		"refused": refused[0]["text"] if refused.size() == 1 else "",
		"replays": resumed != null and resumed.record() == session.record(),
	}


## An exact stroke from the first address, a second one refused while the first plays, and the
## record replayed.
func _exact(course: GolfCourse, profile: Dictionary) -> Dictionary:
	var session := GolfSession.open_hole(course, 1, "middle", null, 1, profile, 0)
	var played := session.stroke_exact(1_000_000, "7iron", Vector3(0, 0, -1), 0.8, 0.1)
	var again := session.stroke_exact(1_100_000, "7iron", Vector3(0, 0, -1), 0.8, 0.1)
	var unknown := session.stroke_exact(1_200_000, "8wood", Vector3(0, 0, -1), 0.8, 0.1)
	var resumed := GolfSession.resume(course, session.record(), 0, profile, 0)
	session.advance(60_000_000)
	return {
		"kinds": played.map(func(event: Dictionary) -> int: return event["kind"]),
		"strokes": session.view(60_000_000)["hole"]["strokes"],
		"samples": session.last_result()["positions"].size(),
		"again": again[0]["text"] if again.size() == 1 else "",
		"unknown": unknown[0]["text"] if unknown.size() == 1 else "",
		"replays": resumed != null and resumed.record() == session.record(),
	}
