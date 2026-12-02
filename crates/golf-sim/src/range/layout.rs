//! The practice ground as plain data: its surfaces, its stations, its targets and the cup. The
//! range builds its ground from it and a view draws it, so the two cannot disagree. Positions are
//! world metres, with the range running down -z from the tee.

use golf_sim_base::{ClubId, Real, Surface, Vec2, Vec3, num::roundi};

const YARD: Real = 0.9144;
const FOOT: Real = 0.3048;

/// A rectangle on the plan: x and z of its low corner, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub position: Vec2,
    pub size: Vec2,
}

impl Rect {
    pub const fn new(x: Real, z: Real, width: Real, depth: Real) -> Self {
        Self {
            position: Vec2::new(x, z),
            size: Vec2::new(width, depth),
        }
    }

    pub fn end(self) -> Vec2 {
        Vec2::new(self.position.x + self.size.x, self.position.y + self.size.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub surface: Surface,
    pub rect: Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    pub name: &'static str,
    /// One entry for each target choice: where the ball is played from, what it is played at,
    /// and the choice's label.
    pub spots: Vec<Vec3>,
    pub targets: Vec<Vec3>,
    pub target_labels: Vec<String>,
    pub default_target: usize,
    /// The lies this station offers, as indices into the setup's lies.
    pub lies: Vec<usize>,
    /// Where the lie follows the club: a wood is teed, and an iron or a wedge plays off the turf.
    pub lie_follows_club: bool,
    /// False where the ground must stay level, as on the putting green.
    pub stances: bool,
    pub default_club: ClubId,
    pub plays_to_cup: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RangeLayout {
    /// The mown field, from the back of the tee line to past the last target.
    pub field: Rect,
    /// Surface patches over the fairway field. A later area covers an earlier one.
    pub areas: Vec<Area>,
    pub stations: Vec<Station>,
    /// The hole on the practice green.
    pub cup: Vec3,
    /// Distance markers down the range: where each stands and the yards it shows.
    pub marker_positions: Vec<Vec3>,
    pub marker_yards: Vec<i64>,
}

impl RangeLayout {
    /// The range tee with its targets every 25 yards, and the short-game area to its right.
    pub fn standard() -> Self {
        let mut layout = Self {
            field: Rect::new(-70.0, -330.0, 190.0, 350.0),
            areas: Vec::new(),
            stations: Vec::new(),
            cup: Vec3::new(82.0, 0.0, -40.0),
            marker_positions: Vec::new(),
            marker_yards: Vec::new(),
        };
        layout.add_area(Surface::Rough, Rect::new(-70.0, -330.0, 22.0, 350.0));
        layout.add_area(Surface::Tee, Rect::new(-14.0, -3.0, 28.0, 6.0));

        let mut tee = Station {
            name: "Range tee",
            spots: Vec::new(),
            targets: Vec::new(),
            target_labels: Vec::new(),
            default_target: 4,
            lies: vec![0, 1, 2, 3, 4, 5],
            lie_follows_club: true,
            stances: true,
            default_club: ClubId::Iron7,
            plays_to_cup: false,
        };
        let offsets = [
            -12.0, 10.0, -6.0, 14.0, 0.0, -16.0, 8.0, -10.0, 0.0, 14.0, -8.0,
        ];
        for (k, offset) in (0_i64..).zip(offsets) {
            let yards = 50 + 25 * k;
            let target = Vec3::new(offset, 0.0, -(yards as Real) * YARD);
            tee.spots.push(Vec3::ZERO);
            tee.targets.push(target);
            tee.target_labels.push(format!("{yards} yd"));
            layout
                .marker_positions
                .push(Vec3::new(-36.0, 0.0, -(yards as Real) * YARD));
            layout.marker_yards.push(yards);
            if yards % 50 == 0 {
                layout.add_area(
                    Surface::Green,
                    Rect::new(target.x - 7.0, target.z - 7.0, 14.0, 14.0),
                );
            }
        }
        layout.stations.push(tee);

        // The short-game area sits right of the range: a practice green with a fringe, one
        // greenside bunker on its left, and rough on its right.
        layout.add_area(Surface::Rough, Rect::new(98.0, -62.0, 22.0, 80.0));
        layout.add_area(Surface::Fringe, Rect::new(68.0, -54.0, 28.0, 28.0));
        layout.add_area(Surface::Green, Rect::new(70.0, -52.0, 24.0, 24.0));
        layout.add_area(Surface::Bunker, Rect::new(56.0, -48.0, 9.0, 14.0));

        let toward_tee = Vec3::new(0.0, 0.0, 1.0);
        let chipping = layout.cup_station("Chipping", &[16.0, 20.0, 25.0], toward_tee, 1);
        let pitching = layout.cup_station("Pitching", &[35.0, 45.0, 55.0], toward_tee, 0);
        let bunker = Station {
            lies: vec![5],
            ..layout.cup_station(
                "Greenside bunker",
                &[22.0],
                Vec3::new(-1.0, 0.0, 0.05).normalized(),
                0,
            )
        };
        let green = Station {
            lies: vec![7, 6],
            default_club: ClubId::Putter,
            stances: false,
            ..layout.cup_station(
                "Putting green",
                &[1.5, 3.0, 6.0, 9.0],
                Vec3::new(0.3, 0.0, 1.0).normalized(),
                2,
            )
        };
        layout.stations.extend([chipping, pitching, bunker, green]);
        layout
    }

    /// A station of the sand wedge whose choices are distances from the cup along `away`, a
    /// horizontal unit vector.
    fn cup_station(
        &self,
        name: &'static str,
        distances_m: &[Real],
        away: Vec3,
        default_target: usize,
    ) -> Station {
        let spots = distances_m
            .iter()
            .map(|&distance| self.cup + away * distance)
            .collect();
        let target_labels = distances_m
            .iter()
            .map(|&distance| {
                if distance < 10.0 {
                    format!("{} ft", roundi(distance / FOOT))
                } else {
                    format!("{} yd", roundi(distance / YARD))
                }
            })
            .collect();
        Station {
            name,
            spots,
            targets: vec![self.cup; distances_m.len()],
            target_labels,
            default_target,
            lies: vec![1, 2, 3, 4],
            lie_follows_club: false,
            stances: true,
            default_club: ClubId::SandWedge,
            plays_to_cup: true,
        }
    }

    fn add_area(&mut self, surface: Surface, rect: Rect) {
        self.areas.push(Area { surface, rect });
    }
}
