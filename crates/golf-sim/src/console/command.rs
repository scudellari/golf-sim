//! A person's stamped inputs, as the consuming game's `Command` carries them.

use golf_sim_base::{
    Error, Real, Vec2,
    variant::{Dict, Variant},
};
use golf_sim_stroke::address::Setting;

/// The reference's `Command.Kind`, in its order, so a kind's index is its wire value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Club,
    ClubStep,
    IntentStep,
    Adjust,
    AimStep,
    AimTurn,
    ResetAddress,
    Flagstick,
    PresetSelect,
    PresetSave,
    PresetUpdate,
    PresetDelete,
    PresetRename,
    StarterPresets,
    SwingPress,
    Steer,
    Skip,
    PlaySetting,
    RangeStep,
    RangeSelect,
    RangeClearHistory,
    GoForward,
    NextHole,
    SwingLength,
    PickUp,
    Relief,
    AimAt,
    RangeAt,
    SwingInput,
    SwingSetup,
    StepOut,
    Practice,
    SwingDemo,
    SwingReplay,
    SwingListen,
}

impl Kind {
    const ALL: [Self; 35] = [
        Self::Club,
        Self::ClubStep,
        Self::IntentStep,
        Self::Adjust,
        Self::AimStep,
        Self::AimTurn,
        Self::ResetAddress,
        Self::Flagstick,
        Self::PresetSelect,
        Self::PresetSave,
        Self::PresetUpdate,
        Self::PresetDelete,
        Self::PresetRename,
        Self::StarterPresets,
        Self::SwingPress,
        Self::Steer,
        Self::Skip,
        Self::PlaySetting,
        Self::RangeStep,
        Self::RangeSelect,
        Self::RangeClearHistory,
        Self::GoForward,
        Self::NextHole,
        Self::SwingLength,
        Self::PickUp,
        Self::Relief,
        Self::AimAt,
        Self::RangeAt,
        Self::SwingInput,
        Self::SwingSetup,
        Self::StepOut,
        Self::Practice,
        Self::SwingDemo,
        Self::SwingReplay,
        Self::SwingListen,
    ];
}

/// The reference's `Command.IntentField`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntentField {
    Shape,
    Height,
    SwingLength,
}

/// One input and what it carries. A kind the console does not take yet is kept by its kind, so
/// a trace that holds one still reads.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// The club at this index of the bag, counted from the driver.
    Club(i64),
    ClubStep(i32),
    IntentStep {
        field: IntentField,
        steps: i32,
    },
    Adjust {
        setting: Setting,
        steps: i32,
        big: bool,
    },
    /// Steps of half a degree, or of five degrees when big. Positive is right.
    AimStep {
        steps: i32,
        big: bool,
    },
    AimTurn(Real),
    /// A plan point (x, z) of the course.
    AimAt(Vec2),
    RangeAt {
        point: Vec2,
        above_ground_m: Real,
    },
    SwingLength {
        power: Real,
        fine: bool,
    },
    ResetAddress,
    Flagstick(bool),
    /// The preset slot of the club's group. Slot 0 is Stock.
    PresetSelect(i64),
    /// Saves the address in hand as a new preset. An empty name gets a numbered one.
    PresetSave(String),
    /// Stores the address in hand in the selected slot. In slot 0 it retunes the player's Stock.
    PresetUpdate,
    /// Deletes a slot's preset. Slot 0 puts the built-in Stock back.
    PresetDelete(i64),
    PresetRename {
        slot: i64,
        name: String,
    },
    /// The first visit's choice: load the starter presets, or start without them.
    StarterPresets(bool),
    /// A play setting by the reference's `PlaySettings.Key`, and its value.
    PlaySetting {
        key: i64,
        value: Real,
    },
    SwingPress,
    Steer(Vec2),
    Skip,
    GoForward,
    NextHole,
    Relief,
    PickUp,
    /// Steps a range option's choice, wrapping past either end.
    RangeStep {
        option: i64,
        steps: i32,
    },
    /// Selects a range option's choice by its index.
    RangeSelect {
        option: i64,
        choice: i32,
    },
    RangeClearHistory,
    /// One input of a swing style: a lane's key edge, a mouse button's edge, or the pointer's raw
    /// motion in screen pixels. `kind` is the swing stamp's kind: motion, key down or up, button
    /// down or up. `code` is the lane's index, or the button.
    SwingInput {
        kind: i64,
        code: i64,
        raw: Vec2,
    },
    /// The swing setup for this session, as the reference's `SwingSetup.to_text()` writes it.
    SwingSetup(String),
    StepOut,
    Practice,
    /// The demo key, by the reference's `Command.Demo`.
    SwingDemo(i64),
    /// The listen key: on the range, the style's rhythm made on every moment, to listen to.
    SwingListen,
    Other(Kind),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub time_usec: i64,
    pub input: Input,
}

impl Command {
    pub fn new(time_usec: i64, input: Input) -> Self {
        Self { time_usec, input }
    }

    /// Reads a command from its fields, as the reference's `Snapshot.of(command)` writes them.
    pub fn from_dict(dict: &Dict) -> Result<Self, Error> {
        let int = |key: &str| match dict.get(key) {
            Some(Variant::Int(value)) => Ok(value.value()),
            _ => Err(malformed(key, "expected an int")),
        };
        let real = |key: &str| match dict.get(key) {
            Some(Variant::Float(value)) => Ok(value.value()),
            _ => Err(malformed(key, "expected a float")),
        };
        let flag = |key: &str| match dict.get(key) {
            Some(Variant::Bool(value)) => Ok(*value),
            _ => Err(malformed(key, "expected a bool")),
        };
        let text = |key: &str| match dict.get(key) {
            Some(value) => value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| malformed(key, "expected a string")),
            None => Err(malformed(key, "expected a string")),
        };
        let vector = || match dict.get("vector") {
            Some(Variant::Vector2(value)) => Ok(Vec2::new(value.values[0], value.values[1])),
            _ => Err(malformed("vector", "expected a Vector2")),
        };
        let steps = || {
            int("steps").and_then(|steps| {
                i32::try_from(steps).map_err(|_| malformed("steps", "out of range"))
            })
        };
        let kind = usize::try_from(int("kind")?)
            .ok()
            .and_then(|index| Kind::ALL.get(index).copied())
            .ok_or_else(|| malformed("kind", "unknown command kind"))?;
        let input = match kind {
            Kind::Club => Input::Club(int("index")?),
            Kind::ClubStep => Input::ClubStep(steps()?),
            Kind::IntentStep => Input::IntentStep {
                field: match int("index")? {
                    0 => IntentField::Shape,
                    1 => IntentField::Height,
                    2 => IntentField::SwingLength,
                    _ => return Err(malformed("index", "unknown intent field")),
                },
                steps: steps()?,
            },
            Kind::Adjust => Input::Adjust {
                setting: usize::try_from(int("index")?)
                    .ok()
                    .and_then(|index| Setting::ALL.get(index).copied())
                    .ok_or_else(|| malformed("index", "unknown setting"))?,
                steps: steps()?,
                big: flag("big")?,
            },
            Kind::AimStep => Input::AimStep {
                steps: steps()?,
                big: flag("big")?,
            },
            Kind::AimTurn => Input::AimTurn(real("amount")?),
            Kind::AimAt => Input::AimAt(vector()?),
            Kind::RangeAt => Input::RangeAt {
                point: vector()?,
                above_ground_m: real("amount")?,
            },
            Kind::SwingLength => Input::SwingLength {
                power: real("amount")?,
                fine: flag("big")?,
            },
            Kind::ResetAddress => Input::ResetAddress,
            Kind::PresetSelect => Input::PresetSelect(int("index")?),
            Kind::PresetSave => Input::PresetSave(text("text")?),
            Kind::PresetUpdate => Input::PresetUpdate,
            Kind::PresetDelete => Input::PresetDelete(int("index")?),
            Kind::PresetRename => Input::PresetRename {
                slot: int("index")?,
                name: text("text")?,
            },
            Kind::StarterPresets => Input::StarterPresets(flag("big")?),
            Kind::PlaySetting => Input::PlaySetting {
                key: int("index")?,
                value: real("amount")?,
            },
            Kind::Flagstick => Input::Flagstick(flag("big")?),
            Kind::SwingPress => Input::SwingPress,
            Kind::Steer => Input::Steer(vector()?),
            Kind::Skip => Input::Skip,
            Kind::GoForward => Input::GoForward,
            Kind::NextHole => Input::NextHole,
            Kind::Relief => Input::Relief,
            Kind::PickUp => Input::PickUp,
            Kind::RangeStep => Input::RangeStep {
                option: int("index")?,
                steps: steps()?,
            },
            Kind::RangeSelect => Input::RangeSelect {
                option: int("index")?,
                choice: steps()?,
            },
            Kind::RangeClearHistory => Input::RangeClearHistory,
            Kind::SwingInput => Input::SwingInput {
                kind: int("index")?,
                code: int("steps")?,
                raw: vector()?,
            },
            Kind::SwingSetup => Input::SwingSetup(text("text")?),
            Kind::StepOut => Input::StepOut,
            Kind::Practice => Input::Practice,
            Kind::SwingDemo => Input::SwingDemo(int("index")?),
            Kind::SwingListen => Input::SwingListen,
            other => Input::Other(other),
        };
        Ok(Self::new(int("time_usec")?, input))
    }
}

fn malformed(key: &str, message: &str) -> Error {
    Error::Malformed {
        path: format!("command.{key}"),
        message: message.into(),
    }
}
