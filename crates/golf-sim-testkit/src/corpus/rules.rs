use golf_sim_base::{
    PromptKind, Real, Surface, Vec2, Vec3,
    digest::object,
    trace::NoProbe,
    variant::{self, Array, Components, Dict, FloatWidth, Variant},
};
use golf_sim_course::{
    course::{Course, LegalKind, PenaltyColor},
    legal::{Area, LegalMap},
};
use golf_sim_rules::{
    relief::{self, AbnormalCondition, AbnormalKind},
    rulings::{
        Consequence, HoleRules, PenaltyAreaValue, ReliefArea, ReliefOption, RulesRefusal,
        RulesStep, Ruling, Status,
    },
    transitions,
};
use golf_sim_stroke::results::{DropResult, End, StrokeOutcome};

use super::read::{self, FieldError, Read};

mod ground;
mod relief_fixture;

pub(super) use relief_fixture::{project, uses_generated_stroke};

pub(super) fn run(case: &Dict, sand: Option<&Course>, drift: bool) -> Result<Variant, String> {
    let call = read::text_at(case, "call")?;
    let input = read::dict_at(case, "input")?;
    let actual = replay(call, input, sand)
        .map_err(|error| error.within("input"))?
        .ok_or_else(|| format!("call: unexpected rules call {call}"))?;
    if drift || integers_match(read::field(case, "output")?, &actual) {
        Ok(actual)
    } else {
        Err("integer output differs".into())
    }
}

/// Replays a rules call, or returns `None` for a call this runner does not know.
fn replay(call: &str, input: &Dict, sand: Option<&Course>) -> Read<Option<Variant>> {
    let rules = || read::at(input, "rules", read_rules);
    let relief = || read::at(input, "area", read_relief);
    let legal = || {
        read::at(input, "legal", |legal| {
            legal_course(read::dict(legal)?, sand)
        })
    };
    let from_area = || read::at(input, "from_area", |code| choice(AREAS, code));
    Ok(Some(match call {
        "rules.start_hole" => {
            step_value(&transitions::start_hole(read::vec3_at(input, "tee_spot")?))
        }
        "rules.after_stroke" => {
            let course = legal()?;
            step_value(&transitions::after_stroke(
                &rules()?,
                &read::at(input, "outcome", read_outcome)?,
                &course.legal(),
                read::at(input, "hole", optional_point)?,
                usize::try_from(read::integer_at(input, "attempt")?).ok(),
                read::boolean_at(input, "doubtful")?,
            ))
        }
        "rules.status" => {
            let course = legal()?;
            enum_value(
                STATUSES,
                transitions::status(&read::at(input, "outcome", read_outcome)?, &course.legal()),
            )
        }
        "rules.consequence" => {
            let status = usize::try_from(read::integer_at(input, "found")?)
                .ok()
                .and_then(|id| STATUSES.get(id));
            // An invalid wire status has no corresponding Rust enum variant.
            status.map_or_else(
                || (-1).into(),
                |&status| enum_value(CONSEQUENCES, transitions::consequence(status)),
            )
        }
        "rules.go_forward" => step_value(&transitions::go_forward(
            &rules()?,
            read::at(input, "area", |area| read::nullable(area, read_relief))?,
            from_area()?,
        )),
        "rules.provisional_available" => {
            Variant::Bool(transitions::provisional_available(&rules()?))
        }
        "rules.declare_provisional" => step_value(&transitions::declare_provisional(
            &rules()?,
            relief()?,
            from_area()?,
        )),
        "rules.penalty_options" => array(
            transitions::penalty_options(&rules()?)
                .into_iter()
                .map(|option| enum_value(OPTIONS, option)),
        ),
        "rules.relief_available" => Variant::Bool(relief::relief_available(
            &rules()?,
            &legal()?.legal(),
            &relief()?,
            &read::at(input, "condition", read_condition)?,
        )),
        "rules.ask_relief" => step_value(&relief::ask_relief(
            &rules()?,
            relief()?,
            &legal()?.legal(),
            &mut NoProbe,
        )),
        "rules.unplayable_options" => array(
            relief::unplayable_options(
                &rules()?,
                read::boolean_at(input, "in_bunker")?,
                read::boolean_at(input, "in_penalty")?,
            )
            .into_iter()
            .map(|option| enum_value(OPTIONS, option)),
        ),
        "rules.declare_unplayable" => step_value(&relief::declare_unplayable(
            &rules()?,
            relief()?,
            &legal()?.legal(),
            from_area()?,
            &mut NoProbe,
        )),
        "rules.embedded_available" => Variant::Bool(relief::embedded_available(
            &rules()?,
            &relief()?,
            &legal()?.legal(),
        )),
        "rules.embedded_relief" => step_value(&relief::embedded_relief(
            &rules()?,
            relief()?,
            &legal()?.legal(),
            &mut NoProbe,
        )),
        "rules.after_drop" => {
            let drop = read::dict_at(input, "drop")?;
            let first = read::at(drop, "first", optional_point);
            let rest = read::at(drop, "rest", optional_point);
            let point = |result: Read<_>| result.map_err(|error: FieldError| error.within("drop"));
            step_value(&relief::after_drop(
                &rules()?,
                &DropResult {
                    first: point(first)?,
                    rest: point(rest)?,
                },
                &legal()?.legal(),
                &mut NoProbe,
            ))
        }
        "rules.place" => step_value(&relief::place(
            &rules()?,
            read::vec3_at(input, "spot")?,
            &mut NoProbe,
        )),
        "rules.choose_penalty" => step_value(&relief::choose_penalty(
            &rules()?,
            relief()?,
            from_area()?,
            &mut NoProbe,
        )),
        _ => return Ok(None),
    }))
}

pub(super) const STATUSES: &[Status] = &[
    Status::Holed,
    Status::OutOfBounds,
    Status::Lost,
    Status::InWater,
    Status::InPlay,
    Status::PenaltyArea,
    Status::Doubtful,
];
pub(super) const CONSEQUENCES: &[Consequence] = &[
    Consequence::Holed,
    Consequence::AsItLies,
    Consequence::MaybeLost,
    Consequence::LastSpot,
    Consequence::Drop,
    Consequence::Place,
    Consequence::Relief,
    Consequence::Choose,
    Consequence::ProvisionalPlay,
];
pub(super) const PROMPTS: &[PromptKind] = &[
    PromptKind::Play,
    PromptKind::MaybeLost,
    PromptKind::Done,
    PromptKind::Choose,
    PromptKind::Drop,
    PromptKind::Place,
];
pub(super) const OPTIONS: &[ReliefOption] = &[
    ReliefOption::Cancel,
    ReliefOption::StrokeAndDistance,
    ReliefOption::BackOnLine,
    ReliefOption::Lateral,
    ReliefOption::OutsideBunker,
    ReliefOption::TemporaryWater,
    ReliefOption::GroundUnderRepair,
    ReliefOption::ImmovableObstruction,
    ReliefOption::Embedded,
    ReliefOption::BunkerAbnormalOutside,
    ReliefOption::Provisional,
];
pub(super) const AREAS: &[Area] = &[
    Area::General,
    Area::Teeing,
    Area::Green,
    Area::Bunker,
    Area::Penalty,
];
pub(super) const ENDS: &[End] = &[End::AtRest, End::Holed, End::InWater, End::TimedOut];
const NO_POINT: Vec3 = Vec3::new(Real::INFINITY, Real::INFINITY, Real::INFINITY);

fn read_outcome(value: &Variant) -> Read<StrokeOutcome> {
    let outcome = read::dict(value)?;
    let point = |key| read::vec3_at(outcome, key);
    let optional = |key| read::at(outcome, key, optional_point);
    Ok(StrokeOutcome {
        end: read::at(outcome, "end", |code| choice(ENDS, code))?,
        start: point("start")?,
        rest: point("rest")?,
        rest_surface: read::at(outcome, "rest_surface", |code| choice(Surface::ALL, code))?,
        ball_radius_m: read::real_at(outcome, "ball_radius_m")?,
        carry_m: read::real_at(outcome, "carry_m")?,
        total_m: read::real_at(outcome, "total_m")?,
        embedded: read::boolean_at(outcome, "embedded")?,
        penalty_entry: optional("penalty_entry")?,
        marks: Vec::new(),
    })
}

fn read_rules(value: &Variant) -> Read<HoleRules> {
    let rules = read::dict(value)?;
    let rulings = read::items_at(rules, "rulings")?;
    Ok(HoleRules {
        tee: read::vec3_at(rules, "tee")?,
        rulings: (0..rulings.len())
            .map(|index| read::item(rulings, index, read_ruling))
            .collect::<Read<_>>()
            .map_err(|error| error.within("rulings"))?,
    })
}

fn read_ruling(value: &Variant) -> Read<Ruling> {
    let ruling = read::dict(value)?;
    let point = |key| read::vec3_at(ruling, key);
    let optional = |key| read::at(ruling, key, optional_point);
    let flag = |key| read::boolean_at(ruling, key);
    let count = |key| read::at(ruling, key, read::index);
    Ok(Ruling {
        status: read::at(ruling, "status", |code| choice(STATUSES, code))?,
        consequence: read::at(ruling, "next", |code| choice(CONSEQUENCES, code))?,
        penalty_strokes: count("penalty_strokes")?,
        reason: None,
        relief: read::at(ruling, "relief", |area| read::nullable(area, read_relief))?,
        drops: count("drops")?,
        place_at: optional("place_at")?,
        penalty_area: read::at(ruling, "penalty_area", |area| {
            read::nullable(area, read_penalty)
        })?,
        penalty_entry: optional("penalty_entry")?,
        playable_in_penalty_area: flag("playable_in_penalty_area")?,
        embedded: flag("embedded")?,
        attempt: usize::try_from(read::integer_at(ruling, "attempt")?).ok(),
        provisional: read::at(ruling, "provisional", |rules| {
            read::nullable(rules, |rules| read_rules(rules).map(Box::new))
        })?,
        provisional_from_last: flag("provisional_from_last")?,
        from: point("from")?,
        rest: point("rest")?,
        spot: optional("spot")?,
    })
}

fn read_relief(value: &Variant) -> Read<ReliefArea> {
    let area = read::dict(value)?;
    let point = |key| read::vec3_at(area, key);
    let outline = |key| read::at(area, key, read::outline);
    let required_area = read::integer_at(area, "required_area")?;
    Ok(ReliefArea {
        option: read::at(area, "option", |code| choice(OPTIONS, code))?,
        reference: point("reference")?,
        hole: point("hole")?,
        club_length_m: read::real_at(area, "club_length_m")?,
        bunker: outline("bunker")?,
        penalty_area: read::at(area, "penalty_area", |area| {
            read::nullable(area, read_penalty)
        })?,
        tee: outline("tee")?,
        green: outline("green")?,
        // The reference implementation writes -1 for no required area.
        required_area: if required_area < 0 {
            None
        } else {
            Some(read::at(area, "required_area", |code| choice(AREAS, code))?)
        },
        green_placement: read::boolean_at(area, "green_placement")?,
        condition: read::at(area, "condition", |condition| {
            read::nullable(condition, read_condition)
        })?,
        footprint: outline("footprint")?,
        ball_radius_m: read::real_at(area, "ball_radius_m")?,
    })
}

fn read_kind(value: &Variant) -> Read<AbnormalKind> {
    Ok(match read::text(value)? {
        "Temporary water" => AbnormalKind::TemporaryWater,
        "Ground under repair" => AbnormalKind::GroundUnderRepair,
        "Immovable obstruction" => AbnormalKind::ImmovableObstruction,
        label => return Err(FieldError::new("", format!("unknown condition {label:?}"))),
    })
}

fn read_condition(value: &Variant) -> Read<AbnormalCondition> {
    let condition = read::dict(value)?;
    Ok(AbnormalCondition::new(
        read::at(condition, "name", read_kind)?,
        read::at(condition, "outline", read::outline)?,
    ))
}

fn condition_value(condition: &AbnormalCondition) -> Variant {
    object([
        ("name", condition.kind.name().into()),
        ("outline", outline_value(&condition.outline)),
    ])
}

fn read_penalty(value: &Variant) -> Read<PenaltyAreaValue> {
    let area = read::dict(value)?;
    Ok(PenaltyAreaValue {
        outline: read::at(area, "outline", read::outline)?,
        color: if read::boolean_at(area, "red")? {
            PenaltyColor::Red
        } else {
            PenaltyColor::Yellow
        },
    })
}

fn step_value(step: &RulesStep) -> Variant {
    let prompt = step.prompt();
    let refusal = match step.refusal {
        None => String::new(),
        Some(RulesRefusal::StrokeWhileFinishedOrPending) => {
            "a stroke was played while the hole was finished or a ruling was pending".into()
        }
        Some(RulesRefusal::WrongStrokeSpot { start, ball }) => {
            let point = |p: Vec3| format!("({:?}, {:?}, {:?})", p.x, p.y, p.z);
            format!(
                "the stroke started at {}, but the ball lies at {}",
                point(start),
                point(ball)
            )
        }
        Some(RulesRefusal::NoRulingPending) => {
            "the player went forward with no ruling pending".into()
        }
        Some(RulesRefusal::ProvisionalNotPlayed) => "the provisional has not been played".into(),
        Some(RulesRefusal::ProvisionalUnavailable) => "a provisional ball is unavailable".into(),
        Some(RulesRefusal::NoConditionInterference) => {
            "the condition does not interfere with play".into()
        }
        Some(RulesRefusal::NotInBunker) => "the ball is not in a bunker".into(),
        Some(RulesRefusal::NoCompleteRelief) => "there is no point of complete relief".into(),
        Some(RulesRefusal::UnplayableOptionUnavailable) => {
            "that unplayable-ball option is unavailable".into()
        }
        Some(RulesRefusal::EmbeddedBallUnavailable) => {
            "there is no embedded ball in the general area".into()
        }
        Some(RulesRefusal::NoDropPending) => "no drop is pending".into(),
        Some(RulesRefusal::DropFirstOutsideReliefArea) => {
            "the drop first touched outside the relief area".into()
        }
        Some(RulesRefusal::WrongPlacementSpot) => {
            "the ball must be placed at the required spot".into()
        }
        Some(RulesRefusal::PenaltyOptionUnavailable) => {
            "that penalty-area option is unavailable".into()
        }
        Some(RulesRefusal::HoleFinished) => "the hole is finished".into(),
    };
    object([
        ("rules", rules_value(&step.rules)),
        (
            "prompt",
            object([
                ("kind", enum_value(PROMPTS, prompt.kind)),
                ("ruling", prompt.ruling.map_or(Variant::Nil, ruling_value)),
            ]),
        ),
        ("refusal", Variant::String(refusal)),
    ])
}

pub(super) fn rules_value(rules: &HoleRules) -> Variant {
    object([
        ("tee", point_value(rules.tee)),
        ("rulings", array(rules.rulings.iter().map(ruling_value))),
    ])
}

fn ruling_value(ruling: &Ruling) -> Variant {
    object([
        ("status", enum_value(STATUSES, ruling.status)),
        ("next", enum_value(CONSEQUENCES, ruling.consequence)),
        ("penalty_strokes", (ruling.penalty_strokes as i64).into()),
        (
            "relief",
            ruling.relief.as_ref().map_or(Variant::Nil, relief_value),
        ),
        ("drops", (ruling.drops as i64).into()),
        ("place_at", point_value(ruling.place_at.unwrap_or(NO_POINT))),
        (
            "penalty_area",
            ruling
                .penalty_area
                .as_ref()
                .map_or(Variant::Nil, penalty_value),
        ),
        (
            "penalty_entry",
            point_value(ruling.penalty_entry.unwrap_or(NO_POINT)),
        ),
        (
            "playable_in_penalty_area",
            Variant::Bool(ruling.playable_in_penalty_area),
        ),
        ("embedded", Variant::Bool(ruling.embedded)),
        (
            "attempt",
            ruling.attempt.map_or(-1, |attempt| attempt as i64).into(),
        ),
        (
            "provisional",
            ruling
                .provisional
                .as_deref()
                .map_or(Variant::Nil, rules_value),
        ),
        (
            "provisional_from_last",
            Variant::Bool(ruling.provisional_from_last),
        ),
        ("from", point_value(ruling.from)),
        ("rest", point_value(ruling.rest)),
        ("spot", point_value(ruling.spot.unwrap_or(NO_POINT))),
    ])
}

pub(super) fn relief_value(area: &ReliefArea) -> Variant {
    object([
        ("option", enum_value(OPTIONS, area.option)),
        ("reference", point_value(area.reference)),
        ("hole", point_value(area.hole)),
        ("club_length_m", area.club_length_m.into()),
        ("bunker", outline_value(&area.bunker)),
        (
            "penalty_area",
            area.penalty_area
                .as_ref()
                .map_or(Variant::Nil, penalty_value),
        ),
        ("tee", outline_value(&area.tee)),
        ("green", outline_value(&area.green)),
        (
            "required_area",
            area.required_area
                .map_or_else(|| (-1).into(), |area| enum_value(AREAS, area)),
        ),
        ("green_placement", Variant::Bool(area.green_placement)),
        (
            "condition",
            area.condition
                .as_ref()
                .map_or(Variant::Nil, condition_value),
        ),
        ("footprint", outline_value(&area.footprint)),
        ("ball_radius_m", area.ball_radius_m.into()),
    ])
}

fn penalty_value(area: &PenaltyAreaValue) -> Variant {
    object([
        ("outline", outline_value(&area.outline)),
        ("red", Variant::Bool(area.color == PenaltyColor::Red)),
    ])
}

pub(super) fn legal_value(course: &Course) -> Variant {
    let data = course.data();
    let bounds = data
        .surface_tiles
        .iter()
        .chain(data.property.iter().map(|property| &property.surface))
        .map(|tile| {
            let frame = tile.frame();
            let a = frame.origin;
            let b = frame.span_end();
            outline_value(&[a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)])
        });
    let polygons = |kind| {
        array(
            data.regions
                .iter()
                .filter(move |region| region.legal == kind)
                .map(|region| outline_value(&region.polygon)),
        )
    };
    let penalty_areas = data
        .regions
        .iter()
        .filter(|region| region.legal == LegalKind::PenaltyArea)
        .map(|region| {
            object([
                ("outline", outline_value(&region.polygon)),
                (
                    "red",
                    Variant::Bool(region.penalty_color == PenaltyColor::Red),
                ),
            ])
        });
    object([
        ("in_bounds", array(bounds)),
        ("out_of_bounds", polygons(LegalKind::OutOfBounds)),
        ("lost_ball", polygons(LegalKind::LostBall)),
        ("penalty_areas", array(penalty_areas)),
        (
            "bunkers",
            array(
                data.bunkers
                    .iter()
                    .map(|bunker| outline_value(&bunker.outline)),
            ),
        ),
        (
            "course",
            object([
                ("id", data.id.as_str().into()),
                ("revision", course.revision().into()),
            ]),
        ),
    ])
}

/// A recorded legal map: its areas, and the course whose surface says where its bunkers' sand
/// lies when the map is a course's own.
pub struct LegalCourse<'s> {
    areas: std::sync::Arc<Course>,
    sand: Option<&'s Course>,
}

impl LegalCourse<'_> {
    pub fn legal(&self) -> LegalMap<'_> {
        LegalMap::with_sand(&self.areas, self.sand)
    }
}

/// The course identity a recorded legal map carries when it is a course's own map, which reads
/// its bunkers' sand from the course's surface. A map a reference test builds has none.
pub(super) fn legal_identity(input: &Dict) -> Option<&Dict> {
    input
        .get("legal")
        .and_then(Variant::as_dict)
        .and_then(|legal| legal.get("course"))
        .and_then(Variant::as_dict)
}

fn legal_course<'s>(legal: &Dict, sand: Option<&'s Course>) -> Read<LegalCourse<'s>> {
    let sand = match legal.get("course").and_then(Variant::as_dict) {
        Some(identity) => {
            let id = read::text_at(identity, "id").map_err(|error| error.within("course"))?;
            let revision =
                read::text_at(identity, "revision").map_err(|error| error.within("course"))?;
            let course =
                sand.filter(|course| course.data().id == id && course.revision() == revision);
            Some(course.ok_or_else(|| {
                FieldError::new(
                    "course",
                    format!("course {id} revision {revision} is unavailable"),
                )
            })?)
        }
        None => None,
    };
    Ok(LegalCourse {
        areas: legal_areas(legal)?,
        sand,
    })
}

fn legal_areas(legal: &Dict) -> Read<std::sync::Arc<Course>> {
    let get = |key| read::items_at(legal, key);
    let bounds = get("in_bounds")?
        .iter()
        .map(surface_tile)
        .collect::<Read<_>>()
        .map_err(|error| error.within("in_bounds"))?;
    let mut regions = Vec::new();
    for (key, kind) in [
        ("out_of_bounds", "out_of_bounds"),
        ("lost_ball", "lost_ball"),
    ] {
        regions.extend(get(key)?.iter().map(|polygon| region(kind, polygon, "red")));
    }
    let penalty_areas = get("penalty_areas")?;
    for index in 0..penalty_areas.len() {
        let (outline, color) = read::item(penalty_areas, index, |area| {
            let area = read::dict(area)?;
            let color = if read::boolean_at(area, "red")? {
                "red"
            } else {
                "yellow"
            };
            Ok((read::field(area, "outline")?, color))
        })
        .map_err(|error| error.within("penalty_areas"))?;
        regions.push(region("penalty_area", outline, color));
    }
    let bunkers = get("bunkers")?
        .iter()
        .map(|polygon| {
            object([
                ("id", "".into()),
                ("hole", 0.into()),
                ("outline", polygon.clone()),
                ("floor_m", 0.0.into()),
            ])
        })
        .collect();
    build_synthetic_course(bounds, regions, bunkers).map_err(|error| FieldError::new("", error))
}

fn region(kind: &str, polygon: &Variant, color: &str) -> Variant {
    object([
        ("id", "".into()),
        ("legal", kind.into()),
        ("penalty_color", color.into()),
        ("hole", 0.into()),
        ("polygon", polygon.clone()),
    ])
}

fn surface_tile(polygon: &Variant) -> Read<Variant> {
    let malformed = |message: &str| FieldError::new("", message);
    let [origin, right, end, left] = read::outline(polygon)?
        .as_slice()
        .try_into()
        .map_err(|_| malformed("expected a four-point rectangle"))?;
    if right != Vec2::new(end.x, origin.y) || left != Vec2::new(origin.x, end.y) {
        return Err(malformed("expected an axis-aligned rectangle"));
    }

    // LegalMap takes baked tile spans from CourseData. Recreate those spans from the outlines.
    let span = end - origin;
    if !span.x.is_finite() || !span.y.is_finite() || span.x <= 0.0 || span.y <= 0.0 {
        return Err(malformed("expected finite positive spans"));
    }
    let mut cell = span.x;
    let mut remainder = span.y;
    while remainder != 0.0 {
        (cell, remainder) = (remainder, cell % remainder);
    }
    let width = span.x / cell + 1.0;
    let height = span.y / cell + 1.0;
    if width * height > 4_000_000.0
        || origin.x + (width - 1.0) * cell != end.x
        || origin.y + (height - 1.0) * cell != end.y
        || width.fract() != 0.0
        || height.fract() != 0.0
    {
        return Err(malformed("rectangle has no supported grid"));
    }
    Ok(object([
        ("origin", Variant::Vector2(double([origin.x, origin.y]))),
        ("cell_m", cell.into()),
        ("size", Variant::Vector2i([width as i32, height as i32])),
        (
            "materials",
            Variant::PackedByteArray(vec![0; (width * height) as usize]),
        ),
    ]))
}

pub fn synthetic_course(
    bounds: Vec<Variant>,
    regions: Vec<Variant>,
    bunkers: Vec<Variant>,
) -> Result<std::sync::Arc<Course>, String> {
    build_synthetic_course(bounds, regions, bunkers)
}

fn build_synthetic_course(
    mut bounds: Vec<Variant>,
    regions: Vec<Variant>,
    bunkers: Vec<Variant>,
) -> Result<std::sync::Arc<Course>, String> {
    let empty = || array([]);
    let terrain = object([
        ("origin", Variant::Vector2(double([0.0, 0.0]))),
        ("cell_m", 1.0.into()),
        ("size", Variant::Vector2i([4, 4])),
        ("heights", Variant::PackedFloat32Array(vec![0.0; 16])),
    ]);
    if bounds.is_empty() {
        bounds.push(surface_tile(&outline_value(&[
            Vec2::ZERO,
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 100.0),
            Vec2::new(0.0, 100.0),
        ]))?);
    }
    let material = object([
        ("id", "fairway".into()),
        ("kind", "FAIRWAY".into()),
        ("grass_height_m", 0.0.into()),
        ("grass", "".into()),
        ("soil", "".into()),
        ("drainage", "".into()),
    ]);
    let payload = object([
        ("format", "links-lab-course".into()),
        ("format_version", 1.into()),
        ("bake_version", "0.9.0".into()),
        (
            "course",
            object([
                ("id", "fixture".into()),
                ("name", "Fixture".into()),
                ("location", "".into()),
            ]),
        ),
        ("source_hash", "".into()),
        ("frame", object([("axes", "".into())])),
        ("climate", object([])),
        ("maintenance", object([])),
        ("irrigation", object([])),
        ("materials", array([material])),
        ("terrain_tiles", array([terrain])),
        ("fine_tiles", empty()),
        ("surface_tiles", array(bounds)),
        ("regions", array(regions)),
        ("bunkers", array(bunkers)),
        ("bunker_faces", empty()),
        ("walls", empty()),
        ("rocks", empty()),
        (
            "trees",
            object([
                ("species", empty()),
                ("id", Variant::PackedStringArray(Vec::new())),
                ("species_index", Variant::PackedByteArray(Vec::new())),
                ("base", Variant::PackedVector3Array(double(Vec::new()))),
                ("height_m", Variant::PackedFloat32Array(Vec::new())),
                ("crown_radius_m", Variant::PackedFloat32Array(Vec::new())),
                ("crown_base_m", Variant::PackedFloat32Array(Vec::new())),
                ("trunk_radius_m", Variant::PackedFloat32Array(Vec::new())),
                ("density", Variant::PackedFloat32Array(Vec::new())),
                ("cone", Variant::PackedByteArray(Vec::new())),
            ]),
        ),
        ("holes", empty()),
        (
            "features",
            object([(
                "clubhouse",
                object([
                    ("position", point_value(Vec3::ZERO)),
                    ("size_m", Variant::Vector2(double([0.0, 0.0]))),
                    ("yaw_rad", 0.0.into()),
                ]),
            )]),
        ),
        ("grade_bound", 0.0.into()),
        ("turf_tiles", empty()),
    ]);
    Course::parse(&variant::encode(&payload).map_err(|error| error.to_string())?)
        .map_err(|error| error.to_string())
}

fn integers_match(expected: &Variant, actual: &Variant) -> bool {
    match (expected, actual) {
        (Variant::Int(a), Variant::Int(b)) => a.value() == b.value(),
        (Variant::Dict(a), Variant::Dict(b)) => a.entries().iter().all(|(key, value)| {
            key.as_str()
                .and_then(|key| b.get(key))
                .is_some_and(|actual| integers_match(value, actual))
        }),
        (Variant::Array(a), Variant::Array(b)) => a
            .items
            .iter()
            .zip(&b.items)
            .all(|(a, b)| integers_match(a, b)),
        _ => true,
    }
}

pub(super) fn array(values: impl IntoIterator<Item = Variant>) -> Variant {
    Variant::Array(Array::new(values.into_iter().collect()))
}

fn double<T>(values: T) -> Components<T> {
    Components {
        values,
        width: FloatWidth::Double,
    }
}

pub(super) fn point_value(p: Vec3) -> Variant {
    Variant::Vector3(double([p.x, p.y, p.z]))
}

fn outline_value(points: &[Vec2]) -> Variant {
    Variant::PackedVector2Array(double(points.iter().map(|p| [p.x, p.y]).collect()))
}

fn optional_point(value: &Variant) -> Read<Option<Vec3>> {
    let point = read::vec3(value)?;
    Ok((point != NO_POINT).then_some(point))
}

/// The farthest a complete-relief search may reach. It walks 72 rays in 10 cm steps out to the
/// condition's far edge, so an origin far from its condition would not end.
const MAX_RELIEF_REACH_M: Real = 1000.0;

/// Reads the origin of a complete-relief search and checks that the search can end.
pub(super) fn relief_origin(input: &Dict, area: &ReliefArea) -> Read<Vec3> {
    let origin = read::vec3_at(input, "origin")?;
    // The core's search extent also shifts the outline by each footprint offset.
    let reach = area.condition.as_ref().map_or(0.0, |condition| {
        std::iter::once(Vec2::ZERO)
            .chain(area.footprint.iter().copied())
            .map(|offset| relief::extent_limit(&condition.outline, relief::flat(origin), offset))
            .fold(0.0, Real::max)
    });
    // The search returns at once for an origin that is not finite.
    if !origin.is_finite() || reach <= MAX_RELIEF_REACH_M {
        Ok(origin)
    } else {
        Err(FieldError::new(
            "origin",
            format!(
                "{reach:?} m from its condition, beyond the {MAX_RELIEF_REACH_M} m a search may reach"
            ),
        ))
    }
}

/// Reads a wire enum code as its value in the reference implementation's table.
pub(super) fn choice<T: Copy>(choices: &[T], value: &Variant) -> Read<T> {
    let code = read::integer(value)?;
    usize::try_from(code)
        .ok()
        .and_then(|index| choices.get(index))
        .copied()
        .ok_or_else(|| FieldError::new("", format!("unknown enum value {code}")))
}

/// The wire code of `value`, or -1, which no recorded code matches, for a value the table lacks.
fn enum_value<T: PartialEq>(choices: &[T], value: T) -> Variant {
    choices
        .iter()
        .position(|choice| *choice == value)
        .map_or(-1, |index| index as i64)
        .into()
}

/// The first outside-bunker relief request in the public transitions fixture, with the drop that
/// follows it. `test_course` is the course its legal map reads sand from.
pub fn outside_bunker_case<'s>(
    testdata: &std::path::Path,
    test_course: &'s Course,
) -> super::Result<(HoleRules, ReliefArea, LegalCourse<'s>, Vec3)> {
    let fixture = golf_sim_base::corpus::read(&testdata.join("rules/transitions/fixture.bin"))?;
    let header = fixture.as_dict().ok_or("expected a fixture header")?;
    let mut request = None;
    let mut drop = None;
    for case in super::projection::rows(header) {
        let input = read::dict_at(case, "input")?;
        let rules = || read::at(input, "rules", read_rules);
        let call = read::text_at(case, "call")?;
        if call == "rules.ask_relief" && request.is_none() {
            let area = read::at(input, "area", read_relief)?;
            if area.option == ReliefOption::BunkerAbnormalOutside {
                request = Some((
                    rules()?,
                    area,
                    read::at(input, "legal", |legal| {
                        legal_course(read::dict(legal)?, Some(test_course))
                    })?,
                ));
            }
        } else if call == "rules.after_drop"
            && drop.is_none()
            && rules()?
                .last()
                .and_then(|ruling| ruling.relief.as_ref())
                .is_some_and(|area| area.option == ReliefOption::BunkerAbnormalOutside)
        {
            drop = Some(read::vec3_at(read::dict_at(input, "drop")?, "first")?);
        }
    }
    let (rules, area, course) = request.ok_or("missing outside-bunker relief request")?;
    Ok((
        rules,
        area,
        course,
        drop.ok_or("missing outside-bunker drop")?,
    ))
}
