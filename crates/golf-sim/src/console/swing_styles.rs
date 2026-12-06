//! The swing styles in play: the swing setup a session takes, and a scheme's swing in hand. The
//! meter starts on one press as before. A scheme steps in on the swing key and starts on the first
//! key or button down, hears lane edges and raw pointer motion, and says when it is done. A
//! practice swing is judged, plays no shot, and hands back the style's new calibration.

use golf_sim_base::{
    ClubId, Real, Vec2,
    variant::{Array, Dict, Variant},
};
use golf_sim_stroke::{channels, delivery::DeliveryInput, played::SchemeSwing};
use golf_sim_swing::scheme::{
    self, Scheme, SchemeResult, Style,
    cue::{Cue, TimingReading},
    forgiveness::Level,
    panel::Panel,
    stamp::Stamp,
    tape::{Calibration, Pointer, SchemeSpec, Tape},
};
use serde_json::Value;

use super::{
    command::{Command, Input},
    view::SwingListen,
};
use crate::setup::Mode;

const FORMAT: &str = "swing-setup/1";
/// The reference's `SwingStamp.Kind` of a key or a button going down.
const KEY_DOWN: i64 = 1;
const BUTTON_DOWN: i64 = 3;

/// The player's swing choice for one session: the style, the forgiveness, the guide, the pointer
/// in use and the calibrations made, by style and pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct SwingSetup {
    pub style_id: String,
    pub forgiveness: Level,
    pub guide: bool,
    pub pointer: Pointer,
    /// `<style>/<mouse or trackpad>` to that calibration.
    pub calibrations: Vec<(String, Calibration)>,
    /// True plays putts in a scheme style from its input, as every other club. False, the default,
    /// putts on the meter in every style. The text holds it only when true.
    pub style_putts: bool,
}

impl SwingSetup {
    /// None when `text` is not a setup the reference's `SwingSetup.to_text()` wrote.
    pub fn from_text(text: &str) -> Option<Self> {
        let data: Value = serde_json::from_str(text).ok()?;
        if data.get("format")?.as_str()? != FORMAT {
            return None;
        }
        let forgiveness = data.get("forgiveness")?.as_str()?;
        let pointer = match data.get("pointer")?.as_str()? {
            "Mouse" => Pointer::Mouse,
            "Trackpad" => Pointer::Trackpad,
            _ => return None,
        };
        let style_putts = match data.get("style_putts") {
            None => false,
            Some(value) => value.as_bool()?,
        };
        let calibrations = data
            .get("calibrations")?
            .as_object()?
            .iter()
            .filter_map(|(key, text)| {
                let value: Value = serde_json::from_str(text.as_str()?).ok()?;
                Some((key.clone(), Calibration::from_variant(&variant(&value))?))
            })
            .collect();
        Some(Self {
            style_id: data.get("style")?.as_str()?.to_owned(),
            forgiveness: Level::ALL
                .into_iter()
                .find(|level| level.name() == forgiveness)?,
            guide: data.get("guide")?.as_bool()?,
            pointer,
            calibrations,
            style_putts,
        })
    }

    /// The setup a player has before choosing one: the meter, Championship forgiveness at Tour
    /// and Club at the other levels, and no guide.
    pub fn for_mode(mode: Mode) -> Self {
        Self {
            style_id: "meter".to_owned(),
            forgiveness: if mode == Mode::Tour {
                Level::Championship
            } else {
                Level::Club
            },
            guide: false,
            pointer: Pointer::Mouse,
            calibrations: Vec::new(),
            style_putts: false,
        }
    }

    /// The text a hole record keeps of the setup a hole began with, as the reference's
    /// `HoleRecord.begin` writes it: the style, the forgiveness, the guide and the pointer, with
    /// no calibrations and no `style_putts`. A style id is a plain identifier, so JSON's escaping
    /// of it matches Godot's.
    pub fn record_text(&self) -> String {
        let pointer = match self.pointer {
            Pointer::Mouse => "Mouse",
            Pointer::Trackpad => "Trackpad",
        };
        format!(
            r#"{{"calibrations":{{}},"forgiveness":"{}","format":"{FORMAT}","guide":{},"pointer":"{pointer}","style":{}}}"#,
            self.forgiveness.name(),
            self.guide,
            Value::from(self.style_id.as_str()),
        )
    }

    /// The chosen scheme style, or None for the meter or a style this build does not list, which
    /// plays as the meter.
    pub fn style(&self) -> Option<Style> {
        scheme::find(&self.style_id)
    }

    /// The calibration of the chosen style with the pointer in use: the saved one, or a new one.
    pub fn calibration(&self) -> Calibration {
        let key = calibration_key(&self.style_id, self.pointer);
        self.calibrations
            .iter()
            .find(|(saved, _)| *saved == key)
            .map_or_else(
                || Calibration {
                    pointer: self.pointer,
                    ..Calibration::default()
                },
                |(_, calibration)| calibration.clone(),
            )
    }

    /// This setup with `calibration` kept for the chosen style and the pointer it was made with.
    pub fn with_calibration(&self, calibration: Calibration) -> Self {
        self.with_calibration_for(&self.style_id, calibration)
    }

    /// This setup with `calibration` kept for `style_id` and the pointer it was made with.
    pub fn with_calibration_for(&self, style_id: &str, calibration: Calibration) -> Self {
        let key = calibration_key(style_id, calibration.pointer);
        let mut setup = self.clone();
        setup.calibrations.retain(|(saved, _)| *saved != key);
        setup.calibrations.push((key, calibration));
        setup
    }
}

fn calibration_key(style_id: &str, pointer: Pointer) -> String {
    let pointer = match pointer {
        Pointer::Mouse => "mouse",
        Pointer::Trackpad => "trackpad",
    };
    format!("{style_id}/{pointer}")
}

/// A JSON value as the engine's JSON parser hands it over: every number a float.
fn variant(value: &Value) -> Variant {
    match value {
        Value::Null => Variant::Nil,
        Value::Bool(flag) => Variant::Bool(*flag),
        Value::Number(number) => number.as_f64().unwrap_or(Real::NAN).into(),
        Value::String(text) => text.as_str().into(),
        Value::Array(items) => Variant::Array(Array::new(items.iter().map(variant).collect())),
        Value::Object(fields) => Variant::Dict(Dict::new(
            fields
                .iter()
                .map(|(key, value)| (key.as_str().into(), variant(value)))
                .collect(),
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    SteppedIn,
    Swinging,
    Done,
}

/// A scheme's swing from the step-in. The scheme judges its tape as the stamps come.
pub struct LiveScheme {
    setup: SwingSetup,
    spec: SchemeSpec,
    practice_swings: i64,
    scheme: Box<dyn Scheme>,
    state: State,
    practice: bool,
    calibration_at_start: Calibration,
    judged: Option<SchemeResult>,
    /// A line carried from the swing before, such as a practice swing's note.
    note: String,
    /// True for a demo: it plays a demo tape, never practice, and its panel has no note of its own.
    demo: bool,
    /// The practice swing this one follows. Its panel shows while this one stands stepped in.
    before: Option<Box<dyn Scheme>>,
}

impl std::fmt::Debug for LiveScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveScheme")
            .field("style", &self.setup.style_id)
            .field("state", &self.state)
            .field("practice", &self.practice)
            .finish_non_exhaustive()
    }
}

impl LiveScheme {
    /// The setup's style stepped in at `now_usec` for the stroke `delivery` would play. None for
    /// the meter, and for a putt unless the setup plays putts in the style.
    pub fn start(setup: &SwingSetup, delivery: &DeliveryInput, now_usec: i64) -> Option<Self> {
        if delivery.club == ClubId::Putter && !setup.style_putts {
            return None;
        }
        Self::on(setup, channels::spec(delivery), now_usec)
    }

    fn on(setup: &SwingSetup, spec: SchemeSpec, now_usec: i64) -> Option<Self> {
        let style = setup.style()?;
        let calibration = setup.calibration();
        let head = style.head(
            spec.clone(),
            setup.forgiveness,
            calibration.clone(),
            now_usec,
        );
        let mut live = Self {
            setup: setup.clone(),
            spec,
            practice_swings: style.practice_swings,
            scheme: style.make(&head),
            state: State::SteppedIn,
            practice: false,
            calibration_at_start: calibration,
            judged: None,
            note: String::new(),
            demo: false,
            before: None,
        };
        live.practice = live.calibrating();
        Some(live)
    }

    /// The panel at address of the swing `start` would begin: the style's lanes at rest and its
    /// help, under its name. None for the meter, whose gauge shows at address on its own.
    pub fn address_panel(setup: &SwingSetup, delivery: &DeliveryInput) -> Option<Panel> {
        if delivery.club == ClubId::Putter && !setup.style_putts {
            return None;
        }
        let style = setup.style()?;
        let head = style.head(
            channels::spec(delivery),
            setup.forgiveness,
            setup.calibration(),
            0,
        );
        let mut panel = style.make(&head).panel_at(-1);
        style.name.clone_into(&mut panel.note);
        panel.guide = setup.guide;
        Some(panel)
    }

    /// The swing's panel. Stepped in after a practice swing, it shows that swing's lanes under this
    /// one's hint. The note counts a calibrating style's practice swings, or says what the swing
    /// before was.
    pub fn panel_at(&self, now_usec: i64) -> Panel {
        let mut panel = self.scheme.panel_at(now_usec);
        if self.demo {
            return panel;
        }
        if let Some(before) = self.before.as_ref().filter(|_| self.stepped_in()) {
            let hint = std::mem::take(&mut panel.hint);
            panel = before.panel_at(now_usec);
            panel.hint = hint;
        }
        if self.calibrating() {
            panel.note = format!(
                "Practice swing {} of {}",
                self.setup.calibration().swings + 1,
                self.practice_swings
            );
        } else if self.practice {
            "Practice swing".clone_into(&mut panel.note);
        } else if self.stepped_in() && !self.note.is_empty() {
            panel.note.clone_from(&self.note);
        }
        panel.guide = self.setup.guide;
        panel.at_usec = now_usec;
        panel
    }

    /// A lane edge, a button edge or the pointer's motion, and the practice key while stepped in.
    pub fn hear(&mut self, command: &Command) {
        match command.input {
            Input::SwingInput { kind, code, raw } => {
                if self.state == State::Done || command.time_usec < self.scheme.tape().start_usec {
                    return;
                }
                // A motion's raw pixels are the engine's single-precision vector, as a tape
                // stores them, so a live judgment and its replay agree.
                let stamp = if kind == 0 {
                    Stamp::motion(command.time_usec, raw)
                } else {
                    let Some(stamp) = Stamp::from_parts(command.time_usec, kind, code, Vec2::ZERO)
                    else {
                        return;
                    };
                    stamp
                };
                self.scheme.feed(stamp);
                if kind == KEY_DOWN || kind == BUTTON_DOWN {
                    self.state = State::Swinging;
                }
                self.settle();
            }
            Input::Practice if self.state == State::SteppedIn => self.practice = true,
            _ => {}
        }
    }

    pub fn advance(&mut self, now_usec: i64) {
        if self.state == State::Done {
            return;
        }
        self.scheme.advance(now_usec);
        self.settle();
    }

    fn settle(&mut self) {
        if self.scheme.is_done() {
            self.state = State::Done;
            let judged = self.scheme.result(&[]);
            self.judged =
                Some(judged.expect("a finished scheme judges its swing with no placement"));
        }
    }

    /// True while the golfer stands over the ball and the swing has not begun.
    pub fn stepped_in(&self) -> bool {
        self.state == State::SteppedIn
    }

    pub fn done(&self) -> bool {
        self.state == State::Done
    }

    pub fn practising(&self) -> bool {
        self.practice
    }

    pub fn impact_usec(&self) -> i64 {
        self.scheme.impact_usec()
    }

    pub fn style_id(&self) -> &str {
        &self.setup.style_id
    }

    /// The finished swing that plays a shot. None for a practice swing and a swing in flight.
    pub fn played(&self) -> Option<SchemeSwing> {
        if self.practice {
            return None;
        }
        let judged = self.judged.as_ref()?;
        Some(SchemeSwing::judged(judged, Some(self.setup.guide)))
    }

    /// The calibration a finished practice swing changed, or None.
    pub fn calibrated(&self) -> Option<Calibration> {
        if self.state != State::Done || !self.practice {
            return None;
        }
        let calibration = self.scheme.calibrated();
        (calibration != self.calibration_at_start).then_some(calibration)
    }

    /// The next swing after a practice swing, stepped in at `now_usec`, with the calibration the
    /// practice swing made. It shows the practice swing while it stands stepped in.
    pub fn again(self, now_usec: i64) -> Self {
        let mut next = Self::on(&self.setup(), self.spec.clone(), now_usec)
            .expect("a scheme's style plays its next swing");
        let note = self.scheme.practice_note();
        next.note = if note.is_empty() {
            "Practice swing: no shot".to_owned()
        } else {
            note
        };
        next.before = self.practice.then_some(self.scheme);
        next
    }

    /// The moments the swing's timed inputs should happen, for the range's timing cue. A demo is
    /// no swing of the player's, so it has none. Stepped in after a practice swing, the cue is that
    /// swing's until this one's wind is in, so a target due after the practice swing ended still
    /// sounds.
    pub fn cue_at(&self, now_usec: i64) -> Option<Cue> {
        if self.demo {
            return None;
        }
        self.scheme
            .cue_at(now_usec)
            .or_else(|| self.before.as_ref()?.cue_at(now_usec))
    }

    /// Each timed gap of the finished swing, practice or not, against its target. None before it
    /// is done, for a demo, and for a style with no cue.
    pub fn timing(&self) -> Option<TimingReading> {
        if self.demo {
            return None;
        }
        let judged = self.judged.as_ref()?;
        TimingReading::of(
            self.scheme.cue_at(judged.impact_usec).as_ref(),
            &judged.checkpoints,
            judged.impact_usec,
        )
    }

    /// The tape of the finished swing, practice or not, for the listen key's rhythm at its pace.
    pub fn judged_tape(&self) -> Option<&Tape> {
        self.judged.as_ref().map(|judged| &judged.tape)
    }

    /// The rhythm of this swing's style made on every moment, from `at_usec`: the ideal's wind at
    /// the pace of `after`, the last finished swing, practice or not, when it was this style's, the
    /// count-in, and each timed input on its target. None for a style with no cue.
    pub fn rhythm(&self, at_usec: i64, after: Option<&Tape>) -> Option<Cue> {
        if !self.scheme.cues() {
            return None;
        }
        let ideal = self.demos(after).into_iter().next()?;
        let mut scheme = self.setup.style()?.make(&ideal.head());
        for &stamp in &ideal.stamps {
            scheme.feed(stamp);
            scheme.advance(stamp.usec);
            if let Some(cue) = scheme.cue_at(stamp.usec) {
                return Some(cue.as_rhythm(at_usec));
            }
        }
        None
    }

    /// What the router sends while this swing is in hand: its lanes, its buttons and the pointer.
    pub fn listen(&self) -> SwingListen {
        let pointer = self.scheme.wants_pointer();
        SwingListen {
            stamps: true,
            lanes: self.scheme.lanes(),
            buttons: self.scheme.reads_buttons(),
            pointer,
            capture: pointer,
        }
    }

    /// The style's demos on this swing's head, the ideal first, at the pace of `last`, the last
    /// swing of this style that played, when there is one.
    pub fn demos(&self, last: Option<&Tape>) -> Vec<Tape> {
        self.scheme
            .demos(last.filter(|tape| tape.scheme == self.setup.style_id))
    }

    /// A fresh judge of `tape`, a demo of this swing's style: it plays a shot, as no practice
    /// swing does.
    pub fn demo(&self, tape: &Tape) -> Self {
        let style = self
            .setup
            .style()
            .expect("a scheme's style judges its demos");
        Self {
            setup: self.setup.clone(),
            spec: self.spec.clone(),
            practice_swings: self.practice_swings,
            scheme: style.make(&tape.head()),
            state: State::SteppedIn,
            practice: false,
            calibration_at_start: tape.calibration.clone(),
            judged: None,
            note: String::new(),
            demo: true,
            before: None,
        }
    }

    /// The setup the session keeps after this swing: a practice swing's new calibration in it.
    pub fn setup(&self) -> SwingSetup {
        self.calibrated().map_or_else(
            || self.setup.clone(),
            |cal| self.setup.with_calibration(cal),
        )
    }

    /// A style that calibrates plays practice swings until its calibration has seen enough.
    fn calibrating(&self) -> bool {
        self.setup.calibration().swings < self.practice_swings
    }
}
