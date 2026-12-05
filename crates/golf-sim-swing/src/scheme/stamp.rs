//! One stamped input edge or pointer motion, and the bindings that turn a host's keys and mouse
//! buttons into a scheme's lanes. A scheme judges only stamps, so its result follows from them and
//! never from the frame they arrived in.

use std::fmt;

use golf_sim_base::{Vec2, variant::single};

use super::Scheme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// Pointer motion as the device reported it, in screen pixels, y down.
    Motion(Vec2),
    /// A lane's edges, by the lane's index in the scheme's lanes: the reference's key edges.
    LaneDown(i64),
    LaneUp(i64),
    /// A mouse button's edges, by the button's index, for a scheme that reads the button itself.
    ButtonDown(i64),
    ButtonUp(i64),
}

/// The record form's kind codes, in the reference's order.
const MOTION: i64 = 0;
const KEY_DOWN: i64 = 1;
const KEY_UP: i64 = 2;
const BUTTON_DOWN: i64 = 3;
const BUTTON_UP: i64 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    /// Microseconds on the swing's clock, the same clock as the tape's start.
    pub usec: i64,
    pub input: Input,
}

impl Stamp {
    pub const fn new(usec: i64, input: Input) -> Self {
        Self { usec, input }
    }

    /// The record form: the kind code, the code (a lane or a button, else 0) and the raw motion.
    pub fn parts(&self) -> (i64, i64, Vec2) {
        match self.input {
            Input::Motion(raw) => (MOTION, 0, raw),
            Input::LaneDown(lane) => (KEY_DOWN, lane, Vec2::ZERO),
            Input::LaneUp(lane) => (KEY_UP, lane, Vec2::ZERO),
            Input::ButtonDown(button) => (BUTTON_DOWN, button, Vec2::ZERO),
            Input::ButtonUp(button) => (BUTTON_UP, button, Vec2::ZERO),
        }
    }

    /// A stamp from its record form, or None for an unknown kind. An edge's raw motion is ignored,
    /// as the reference keeps it and never reads it.
    pub fn from_parts(usec: i64, kind: i64, code: i64, raw: Vec2) -> Option<Self> {
        let input = match kind {
            MOTION => Input::Motion(raw),
            KEY_DOWN => Input::LaneDown(code),
            KEY_UP => Input::LaneUp(code),
            BUTTON_DOWN => Input::ButtonDown(code),
            BUTTON_UP => Input::ButtonUp(code),
            _ => return None,
        };
        Some(Self { usec, input })
    }

    /// Pointer motion as a host reports it, held to the single precision the record form keeps,
    /// so a live swing and its replay from the record judge alike.
    pub fn motion(usec: i64, raw: Vec2) -> Self {
        Self::new(usec, Input::Motion(Vec2::new(single(raw.x), single(raw.y))))
    }

    pub fn raw(&self) -> Vec2 {
        self.parts().2
    }
}

/// A host's control: a key by the host's key code, or a mouse button by its index. The defaults
/// use Godot's codes, as the reference does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Control {
    Key(u32),
    Mouse(u32),
}

impl Control {
    pub const KEY_SPACE: Self = Self::Key(32);
    pub const KEY_A: Self = Self::Key(65);
    pub const KEY_D: Self = Self::Key(68);
    pub const KEY_F: Self = Self::Key(70);
    pub const KEY_S: Self = Self::Key(83);
    pub const MOUSE_LEFT: Self = Self::Mouse(1);
}

impl fmt::Display for Control {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(code) => write!(f, "key {code}"),
            Self::Mouse(button) => write!(f, "mouse button {button}"),
        }
    }
}

/// Each lane's default controls by the lane's name. A scheme's lanes are named, so one table
/// serves every style.
pub const DEFAULT_CONTROLS: [(&str, &[Control]); 6] = [
    ("hips", &[Control::KEY_A]),
    ("chest", &[Control::KEY_S]),
    ("arms", &[Control::KEY_D]),
    ("hands", &[Control::KEY_F]),
    ("body", &[Control::KEY_SPACE]),
    ("hold", &[Control::MOUSE_LEFT, Control::KEY_SPACE]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindingError {
    /// The control already drives another lane of the scheme.
    Taken {
        control: Control,
        lane: String,
    },
    UnknownLane(String),
    /// The scheme reads this mouse button itself, so a lane on it would stamp each press twice.
    ReadByScheme(Control),
}

impl fmt::Display for BindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Taken { control, lane } => {
                write!(
                    f,
                    "The {control} already drives the {lane} lane. Unbind it there first."
                )
            }
            Self::UnknownLane(lane) => write!(f, "The swing has no {lane} lane."),
            Self::ReadByScheme(control) => {
                write!(
                    f,
                    "The swing reads the {control} itself, so no lane can take it."
                )
            }
        }
    }
}

impl std::error::Error for BindingError {}

/// One scheme's controls, lane by lane, in the scheme's lane order. A control drives at most one
/// lane. A mouse button bound to a lane stamps that lane's edges, as a key does, so a scheme never
/// knows which control the player used. Bindings are made from the scheme, so the lanes keep its
/// order and no lane takes a mouse button the scheme reads itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    lanes: Vec<(String, Vec<Control>)>,
    read_by_scheme: Vec<Control>,
}

impl Bindings {
    /// No control on any of the scheme's lanes.
    pub fn empty(scheme: &dyn Scheme) -> Self {
        Self {
            lanes: scheme
                .lanes()
                .into_iter()
                .map(|lane| (lane.to_owned(), Vec::new()))
                .collect(),
            read_by_scheme: scheme
                .reads_buttons()
                .into_iter()
                .filter_map(|button| u32::try_from(button).ok().map(Control::Mouse))
                .collect(),
        }
    }

    /// Each lane's default controls. A default that another lane already holds, or that the scheme
    /// reads itself, is left off.
    pub fn defaults(scheme: &dyn Scheme) -> Self {
        let mut out = Self::empty(scheme);
        let lanes: Vec<String> = out.lanes.iter().map(|(lane, _)| lane.clone()).collect();
        for lane in &lanes {
            let controls = DEFAULT_CONTROLS
                .iter()
                .find(|(name, _)| name == lane)
                .map_or(&[][..], |(_, controls)| *controls);
            for &control in controls {
                let _ = out.bind(lane, control);
            }
        }
        out
    }

    /// Binds `control` to `lane`, beside the lane's other controls. Refuses a lane the scheme does
    /// not have, a mouse button the scheme reads itself, and a control that drives another lane,
    /// naming that lane.
    pub fn bind(&mut self, lane: &str, control: Control) -> Result<(), BindingError> {
        let Some(index) = self.lanes.iter().position(|(name, _)| name == lane) else {
            return Err(BindingError::UnknownLane(lane.to_owned()));
        };
        if self.read_by_scheme.contains(&control) {
            return Err(BindingError::ReadByScheme(control));
        }
        match self.lane_of(control) {
            Some(held) if held == index => Ok(()),
            Some(held) => Err(BindingError::Taken {
                control,
                lane: self.lanes[held].0.clone(),
            }),
            None => {
                self.lanes[index].1.push(control);
                Ok(())
            }
        }
    }

    pub fn unbind(&mut self, control: Control) {
        for (_, controls) in &mut self.lanes {
            controls.retain(|&bound| bound != control);
        }
    }

    pub fn controls(&self, lane: &str) -> &[Control] {
        self.lanes
            .iter()
            .find(|(name, _)| name == lane)
            .map_or(&[], |(_, controls)| controls)
    }

    /// The index of the lane `control` drives.
    pub fn lane_of(&self, control: Control) -> Option<usize> {
        self.lanes
            .iter()
            .position(|(_, controls)| controls.contains(&control))
    }

    /// The stamp of `control` going down or up at `usec`: its lane's edge, or None when it drives
    /// no lane.
    pub fn stamp(&self, control: Control, down: bool, usec: i64) -> Option<Stamp> {
        let lane = i64::try_from(self.lane_of(control)?).ok()?;
        let input = if down {
            Input::LaneDown(lane)
        } else {
            Input::LaneUp(lane)
        };
        Some(Stamp::new(usec, input))
    }
}
