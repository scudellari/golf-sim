//! Swing forgiveness: the same knobs in every scheme. Forgiveness never touches the physics. It
//! scales how a scheme turns the player's deviation into delivery error, and the meter's window.
//!
//! A scheme measures a deviation `dev` against a band of half-width `width` (in the deviation's own
//! unit) and a gain `k` (delivery error per unit of deviation past the band):
//!
//! - `band(dev, width) = sign(dev) * max(0, |dev| - width * tolerance)`, the miss past the window.
//! - `x = min(1, |dev| / (width * tolerance))`, the share of the way to the edge.
//! - `shaped(dev, width) = band(dev, width) + sign(dev) * inside * width * (2x - x^2)`.
//! - `error(dev, width, k) = strength * k * soft(shaped(dev, width), width)`.
//! - `position(dev, width) = dev / (width * tolerance)`: 0 at the centre, 1 at the window's edge.

use golf_sim_base::{Real, fm};

use super::{maxf, minf, signf};

/// `soft` is the identity up to this many widths past the band.
pub const SOFT_FROM_WIDTHS: Real = 4.0;
/// The share of one price's gain that a priced window's cost inside reaches, on every level: Club's
/// strength times its inside.
pub const PRICED_INSIDE: Real = 0.2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Casual,
    #[default]
    Club,
    Championship,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Casual, Self::Club, Self::Championship];

    /// The level's index in the reference's order, which is its record form.
    pub const fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: i64) -> Option<Self> {
        usize::try_from(index)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }

    pub const fn name(self) -> &'static str {
        ["Casual", "Club", "Championship"][self.index()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forgiveness {
    pub level: Level,
    /// Scales the window, the deviation that names no fault.
    pub tolerance: Real,
    /// The gain from a deviation past the band to delivery error.
    pub strength: Real,
    /// Scales the timing bands: a scheme multiplies every timing width by it.
    pub tempo: Real,
    /// The error at the window's edge, as a share of one width's gain past it.
    pub inside: Real,
    /// The meter's timing window over the tuning's base window.
    pub window_scale: Real,
}

impl Forgiveness {
    pub const fn of(level: Level) -> Self {
        let [tolerance, strength, tempo, inside, window_scale] = match level {
            Level::Casual => [2.0, 0.5, 1.6, 0.15, 1.4],
            Level::Club => [1.0, 0.8, 1.0, 0.25, 1.2],
            Level::Championship => [0.6, 1.0, 0.8, 0.12, 1.0],
        };
        Self {
            level,
            tolerance,
            strength,
            tempo,
            inside,
            window_scale,
        }
    }

    pub fn band(&self, dev: Real, width: Real) -> Real {
        signf(dev) * maxf(0.0, dev.abs() - width * self.tolerance)
    }

    /// The deviation's error before the gain: the miss past the window plus the small cost inside.
    pub fn shaped(&self, dev: Real, width: Real) -> Real {
        let edge = width * self.tolerance;
        if edge <= 0.0 {
            return self.band(dev, width);
        }
        let x = minf(1.0, dev.abs() / edge);
        self.band(dev, width) + signf(dev) * self.inside * width * (2.0 * x - x * x)
    }

    pub fn error(&self, dev: Real, width: Real, k: Real) -> Real {
        self.strength * k * soft(self.shaped(dev, width), width)
    }

    /// The deviation's error before the gain with its cost inside the window priced at `price`, in
    /// the deviation's unit, instead of at the window's width: the cost rises from the centre as it
    /// would in a window `price` wide, reaches PRICED_INSIDE of the price's gain `price` from the
    /// centre, and holds there to the window's edge, where the band goes on.
    pub fn priced_shaped(&self, dev: Real, width: Real, price: Real) -> Real {
        if price <= 0.0 {
            return self.shaped(dev, width);
        }
        if self.inside <= 0.0 {
            // The flat band: nothing costs anything inside the window.
            return self.band(dev, width);
        }
        let x = minf(1.0, minf(dev.abs(), width * self.tolerance) / price);
        self.band(dev, width)
            + signf(dev) * PRICED_INSIDE / self.strength * price * (2.0 * x - x * x)
    }

    /// The error with the cost inside priced and scaled by `gain`, the gain past the window kept.
    pub fn priced(&self, dev: Real, width: Real, k: Real, price: Real, gain: Real) -> Real {
        let past = self.band(dev, width);
        self.strength
            * k
            * soft(
                past + gain * (self.priced_shaped(dev, width, price) - past),
                width,
            )
    }

    /// The error in widths, for a scheme whose gains are per width.
    pub fn widths(&self, dev: Real, width: Real) -> Real {
        if width > 0.0 {
            soft(self.shaped(dev, width), width) / width
        } else {
            0.0
        }
    }

    pub fn tempo_width(&self, width: Real) -> Real {
        width * self.tempo
    }

    /// The signed position of `dev` in its band: 0 at the centre, 1 at the edge, past 1 outside.
    /// A band of no width puts any deviation infinitely far out.
    pub fn position(&self, dev: Real, width: Real) -> Real {
        let half = width * self.tolerance;
        if half > 0.0 {
            dev / half
        } else if dev == 0.0 {
            0.0
        } else {
            signf(dev) * Real::INFINITY
        }
    }
}

/// Identity up to four widths, then an asinh shoulder with the same slope at the knee.
pub fn soft(x: Real, width: Real) -> Real {
    let knee = SOFT_FROM_WIDTHS * width;
    let a = x.abs();
    if a <= knee || width <= 0.0 {
        return x;
    }
    signf(x) * (knee + width * fm::asinh((a - knee) / width))
}
