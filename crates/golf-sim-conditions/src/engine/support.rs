//! What the passes share: the calendar and sun arithmetic of the round's date, the course's
//! climate on a day of the year, and the ground: how each drainage class holds water, which
//! surfaces are turf, which zone is a hole's main one of a kind, and shapes over grid cells.

/// Calendar and sun arithmetic. Days of the year count from 1.
pub mod dates {
    use golf_sim_base::{Real, fm, num::deg_to_rad};

    use crate::layers::Season;

    const MONTH_DAYS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    /// The sun's greatest declination, in degrees.
    const TILT_DEG: Real = 23.44;
    /// The first days of spring, summer, fall and winter in a northern year, by the calendar
    /// months that weather records use: March, June, September and December.
    const SEASON_STARTS: [i64; 4] = [60, 152, 244, 335];

    pub fn is_leap(year: i64) -> bool {
        (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
    }

    /// The days of `month` (1 to 12) in `year`, or 0 for a month that is not one.
    pub fn days_in_month(year: i64, month: i64) -> i64 {
        if month == 2 && is_leap(year) {
            return 29;
        }
        usize::try_from(month - 1)
            .ok()
            .and_then(|index| MONTH_DAYS.get(index))
            .copied()
            .unwrap_or(0)
    }

    pub fn is_date(year: i64, month: i64, day: i64) -> bool {
        year >= 1 && (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
    }

    pub fn day_of_year(year: i64, month: i64, day: i64) -> i64 {
        day + (1..month).map(|m| days_in_month(year, m)).sum::<i64>()
    }

    /// (month, day) of a day of the year.
    pub fn month_and_day(year: i64, day_of_year: i64) -> (i64, i64) {
        let mut left = day_of_year;
        for month in 1..=12 {
            let length = days_in_month(year, month);
            if left <= length {
                return (month, left);
            }
            left -= length;
        }
        (12, 31)
    }

    /// The day of the year of a "MM-DD" text in `year`, or `None` when it is not a date.
    pub fn day_of_text(year: i64, text: &str) -> Option<i64> {
        let parts: Vec<&str> = text.split('-').collect();
        let [month, day] = parts[..] else {
            return None;
        };
        let (month, day) = (month.parse().ok()?, day.parse().ok()?);
        is_date(year, month, day).then(|| day_of_year(year, month, day))
    }

    pub fn season(day_of_year: i64, latitude_deg: Real) -> Season {
        let northern = if (SEASON_STARTS[0]..SEASON_STARTS[1]).contains(&day_of_year) {
            Season::Spring
        } else if (SEASON_STARTS[1]..SEASON_STARTS[2]).contains(&day_of_year) {
            Season::Summer
        } else if (SEASON_STARTS[2]..SEASON_STARTS[3]).contains(&day_of_year) {
            Season::Fall
        } else {
            Season::Winter
        };
        if latitude_deg >= 0.0 {
            return northern;
        }
        match northern {
            Season::Winter => Season::Summer,
            Season::Spring => Season::Fall,
            Season::Summer => Season::Winter,
            Season::Fall => Season::Spring,
        }
    }

    /// Half the length of the day in seconds: sunrise is this long before solar noon and sunset
    /// this long after. The clock is local solar time, with noon at 12:00.
    pub fn half_day_s(day_of_year: i64, latitude_deg: Real) -> Real {
        let tau = std::f64::consts::TAU;
        let declination = deg_to_rad(TILT_DEG) * fm::sin(tau * (284 + day_of_year) as Real / 365.0);
        let cosine = (-fm::tan(deg_to_rad(latitude_deg)) * fm::tan(declination)).clamp(-1.0, 1.0);
        fm::acos(cosine) / tau * 86400.0
    }
}

/// The course's climate profile on one day of the year, read between its monthly normals. The
/// profile is authored data, so every field has a fallback here and nowhere else.
pub mod climate {
    use golf_sim_base::{
        Real,
        num::{deg_to_rad, lerp_angle, lerpf, posmod},
    };
    use golf_sim_course::course::{Course, MonthlyClimate};

    use super::dates;

    const DAYS_PER_MONTH: Real = 365.0 / 12.0;
    /// The latitude of a course whose climate gives none.
    pub const DEFAULT_LATITUDE_DEG: Real = 45.0;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Normals {
        pub low_c: Real,
        pub high_c: Real,
        pub humidity: Real,
        /// The chance that a day has rain, and the mean rain of such a day.
        pub rain_chance: Real,
        pub rain_mm: Real,
        /// The compass bearing the prevailing wind comes from.
        pub wind_from_rad: Real,
        pub wind_mps: Real,
    }

    impl Default for Normals {
        fn default() -> Self {
            Self {
                low_c: 10.0,
                high_c: 20.0,
                humidity: 0.6,
                rain_chance: 0.3,
                rain_mm: 8.0,
                wind_from_rad: 0.0,
                wind_mps: 3.0,
            }
        }
    }

    impl Normals {
        pub fn mean_c(&self) -> Real {
            0.5 * (self.low_c + self.high_c)
        }
    }

    pub fn on(course: &Course, year: i64, day_of_year: i64) -> Normals {
        let months = &course.data().climate.monthly;
        if months.len() != 12 {
            return Normals::default();
        }
        // Each month's normals hold at the middle of the month.
        let at = day_of_year as Real / DAYS_PER_MONTH - 0.5;
        let first = posmod(at.floor() as i64, 12);
        let next = (first + 1) % 12;
        let a = month(&months[first as usize], year, first + 1);
        let b = month(&months[next as usize], year, next + 1);
        let t = at - at.floor();
        Normals {
            low_c: lerpf(a.low_c, b.low_c, t),
            high_c: lerpf(a.high_c, b.high_c, t),
            humidity: lerpf(a.humidity, b.humidity, t),
            rain_chance: lerpf(a.rain_chance, b.rain_chance, t),
            rain_mm: lerpf(a.rain_mm, b.rain_mm, t),
            wind_from_rad: lerp_angle(a.wind_from_rad, b.wind_from_rad, t),
            wind_mps: lerpf(a.wind_mps, b.wind_mps, t),
        }
    }

    pub fn altitude_m(course: &Course) -> Real {
        course.data().climate.altitude_m.unwrap_or(0.0)
    }

    pub fn latitude_deg(course: &Course) -> Real {
        course
            .data()
            .climate
            .latitude_deg
            .unwrap_or(DEFAULT_LATITUDE_DEG)
    }

    fn month(row: &MonthlyClimate, year: i64, month: i64) -> Normals {
        let fallback = Normals::default();
        let [low_c, high_c] = row.temp_c.unwrap_or([fallback.low_c, fallback.high_c]);
        let wet_days = row.rain_days.unwrap_or(9.0);
        Normals {
            low_c,
            high_c,
            humidity: row.humidity.unwrap_or(fallback.humidity),
            rain_chance: (wet_days / dates::days_in_month(year, month) as Real).clamp(0.02, 0.9),
            rain_mm: row.precip_mm.unwrap_or(75.0) / wet_days.max(1.0),
            wind_from_rad: deg_to_rad(row.wind_from_deg.unwrap_or(270.0)),
            wind_mps: row.wind_mps.unwrap_or(fallback.wind_mps),
        }
    }
}

/// What the passes share about the ground.
pub mod ground {
    use std::collections::BTreeSet;

    use golf_sim_base::{
        Real, Surface, Vec2, fm,
        variant::{single, single_sin_cos},
    };
    use golf_sim_course::course::{Course, GroundMaterial};

    use crate::analysis::value::CourseAnalysis;

    /// For each soil drainage class: the moisture the soil holds against gravity (0 dry to 1
    /// saturated), and the hours in which half the water above that drains away. First guesses.
    const DRAINAGE: [(&str, Real, Real); 4] = [
        ("excessive", 0.22, 5.0),
        ("good", 0.27, 14.0),
        ("moderate", 0.32, 30.0),
        ("poor", 0.42, 70.0),
    ];
    const UNKNOWN_DRAINAGE: &str = "moderate";
    pub const TURF: [Surface; 7] = [
        Surface::Tee,
        Surface::Fairway,
        Surface::FirstCut,
        Surface::Rough,
        Surface::DeepRough,
        Surface::Fringe,
        Surface::Green,
    ];

    fn drainage(material: &GroundMaterial) -> (Real, Real) {
        let row = |name: &str| DRAINAGE.iter().find(|(class, _, _)| *class == name);
        let (_, holds, half_life_h) = row(&material.drainage)
            .or_else(|| row(UNKNOWN_DRAINAGE))
            .copied()
            .expect("the unknown class is in the table");
        (holds, half_life_h)
    }

    pub fn holds(material: &GroundMaterial) -> Real {
        drainage(material).0
    }

    pub fn half_life_h(material: &GroundMaterial) -> Real {
        drainage(material).1
    }

    /// The zone of the material of `kind` that covers the most ground on the tile of `hole`, or
    /// -1 when the hole has none.
    pub fn main_zone(course: &Course, analysis: &CourseAnalysis, hole: i64, kind: Surface) -> i64 {
        let mut best = -1;
        let mut most = 0.0;
        for area in analysis.areas.iter().filter(|area| area.hole == hole) {
            for (m, material) in course.data().materials.iter().enumerate() {
                let covered = area.material_area_m2.get(m).copied().unwrap_or(0.0);
                if material.kind == kind && covered > most {
                    most = covered;
                    best = analysis.zone(area.tile, m as i64);
                }
            }
        }
        best
    }

    /// A closed outline of `points` plan points around an ellipse, formed in single precision as
    /// the reference's vectors form it: each point on the unturned ellipse, turned by the
    /// single-precision sine and cosine of the turn, and moved to the centre.
    pub fn ellipse(centre: Vec2, radii: Vec2, turn_rad: Real, points: usize) -> Vec<Vec2> {
        let (sine, cosine) = single_sin_cos(turn_rad);
        (0..points)
            .map(|k| {
                let a = std::f64::consts::TAU * k as Real / points as Real;
                let (x, y) = (single(fm::cos(a) * radii.x), single(fm::sin(a) * radii.y));
                let turned_x = single(single(x * cosine) - single(y * sine));
                let turned_y = single(single(x * sine) + single(y * cosine));
                Vec2::new(single(centre.x + turned_x), single(centre.y + turned_y))
            })
            .collect()
    }

    /// The ellipse that best covers a set of plan points of spacing `cell_m`: its centre, its
    /// radii and its turn. A lone point gives a circle around its cell.
    ///
    /// The centre and the moments are summed in double precision, where the reference sums the
    /// centre in a single-precision vector. The turn of a nearly round patch rests on that
    /// rounding, so it is not held to the reference's (ADR 0020). The radii are padded
    /// in single precision, as the reference's vector is.
    pub fn covering_ellipse(points: &[Vec2], cell_m: Real) -> (Vec2, Vec2, Real) {
        let n = points.len() as Real;
        let mut centre = Vec2::default();
        for p in points {
            centre = plus(centre, *p / n);
        }
        let (mut xx, mut zz, mut xz) = (0.0, 0.0, 0.0);
        for p in points {
            let d = *p - centre;
            xx += d.x * d.x / n;
            zz += d.y * d.y / n;
            xz += d.x * d.y / n;
        }
        let mean = 0.5 * (xx + zz);
        let spread = fm::sqrt((0.25 * (xx - zz) * (xx - zz) + xz * xz).max(0.0));
        let turn = 0.5 * fm::atan2(2.0 * xz, xx - zz);
        // A filled ellipse of radius r has variance r * r / 4 along that axis. Half a cell pads
        // each side.
        let padded = |r: Real| single(single(r) + single(0.5 * single(cell_m)));
        let radii = Vec2::new(
            padded(2.0 * fm::sqrt(mean + spread)),
            padded(2.0 * fm::sqrt((mean - spread).max(0.0))),
        );
        (centre, radii, turn)
    }

    fn plus(a: Vec2, b: Vec2) -> Vec2 {
        Vec2::new(a.x + b.x, a.y + b.y)
    }

    /// A grid cell, (i, j).
    pub type Cell = (i32, i32);

    const RIGHT: Cell = (1, 0);
    const DOWN: Cell = (0, 1);
    const LEFT: Cell = (-1, 0);
    const UP: Cell = (0, -1);

    fn add(a: Cell, b: Cell) -> Cell {
        (a.0 + b.0, a.1 + b.1)
    }

    fn sub(a: Cell, b: Cell) -> Cell {
        (a.0 - b.0, a.1 - b.1)
    }

    /// The groups of a set of grid cells that share edges, each as its cells in the order given.
    /// `cells` holds each cell once.
    pub fn groups(cells: &[Cell]) -> Vec<Vec<Cell>> {
        let present: BTreeSet<Cell> = cells.iter().copied().collect();
        let mut taken = BTreeSet::new();
        let mut out = Vec::new();
        for start in cells {
            if !taken.insert(*start) {
                continue;
            }
            let mut members = vec![*start];
            let mut head = 0;
            while head < members.len() {
                for step in [RIGHT, DOWN, LEFT, UP] {
                    let next = add(members[head], step);
                    if present.contains(&next) && taken.insert(next) {
                        members.push(next);
                    }
                }
                head += 1;
            }
            // The cells in the order given, so the first is the first of the group there too.
            let members: BTreeSet<Cell> = members.into_iter().collect();
            out.push(
                cells
                    .iter()
                    .copied()
                    .filter(|cell| members.contains(cell))
                    .collect(),
            );
        }
        out
    }

    /// The outer edge of a group of grid cells that share edges, as a closed plan polygon. Cell
    /// (i, j) is the square of side `cell_m` centred on `origin + (i, j) * cell_m`. A hole in the
    /// group is not cut out.
    pub fn outline(group: &[Cell], origin: Vec2, cell_m: Real) -> Vec<Vec2> {
        let inside: BTreeSet<Cell> = group.iter().copied().collect();
        // Each side of a cell with no cell beyond it is an edge, walked with the cell on its
        // right. Corner (i, j) is the corner of cell (i, j) toward -x and -z. The corners keep the
        // order they were first met in, as the reference's dictionary does.
        let mut edges: Vec<(Cell, Vec<Cell>)> = Vec::new();
        for cell in group {
            for (beyond, from, to) in [
                (UP, (0, 0), (1, 0)),
                (RIGHT, (1, 0), (1, 1)),
                (DOWN, (1, 1), (0, 1)),
                (LEFT, (0, 1), (0, 0)),
            ] {
                if inside.contains(&add(*cell, beyond)) {
                    continue;
                }
                let (from, to) = (add(*cell, from), add(*cell, to));
                match edges.iter_mut().find(|(corner, _)| *corner == from) {
                    Some((_, ways)) => ways.push(to),
                    None => edges.push((from, vec![to])),
                }
            }
        }
        let ways_of = |edges: &[(Cell, Vec<Cell>)], corner: Cell| -> usize {
            edges
                .iter()
                .position(|(at, _)| *at == corner)
                .expect("every corner an edge reaches starts an edge")
        };
        let mut best = Vec::new();
        let mut best_area = 0.0;
        for first in 0..edges.len() {
            let start = edges[first].0;
            while !edges[first].1.is_empty() {
                let mut corners = vec![start];
                let mut at = edges[first].1.remove(0);
                let mut heading = sub(at, start);
                while at != start {
                    corners.push(at);
                    let index = ways_of(&edges, at);
                    let ways = &mut edges[index].1;
                    // Where two cells meet at a corner only, the walk turns right and stays on its
                    // cell.
                    let turn = (-heading.1, heading.0);
                    let next = ways
                        .iter()
                        .copied()
                        .rfind(|way| sub(*way, at) == turn)
                        .unwrap_or_else(|| ways[0]);
                    let taken = ways.iter().position(|way| *way == next).expect("a way");
                    ways.remove(taken);
                    heading = sub(next, at);
                    at = next;
                }
                let mut polygon = Vec::new();
                let mut area = 0.0;
                let n = corners.len();
                for k in 0..n {
                    let before = corners[(k + n - 1) % n];
                    let after = corners[(k + 1) % n];
                    let corner = corners[k];
                    area += 0.5
                        * (corner.0 as Real * after.1 as Real - after.0 as Real * corner.1 as Real);
                    if sub(corner, before) != sub(after, corner) {
                        // In single precision, as the reference's vectors form it.
                        let at = |base: Real, k: i32| {
                            single(single(base) + single((k as Real - 0.5) * single(cell_m)))
                        };
                        polygon.push(Vec2::new(at(origin.x, corner.0), at(origin.y, corner.1)));
                    }
                }
                // The outer edge turns one way, and the edge of a hole the other.
                if area > best_area {
                    best_area = area;
                    best = polygon;
                }
            }
        }
        best
    }
}

/// The expected values are the reference's, printed from its own functions.
#[cfg(test)]
mod tests {
    use golf_sim_base::{Real, Vec2, local_data};
    use golf_sim_course::course::Course;

    use super::{climate, dates, ground};
    use crate::layers::Season;

    fn near(got: Real, want: Real, scale: Real) -> bool {
        (got - want).abs() <= 1e-9 * scale.max(1.0)
    }

    #[test]
    fn dates_count_as_the_reference_counts_them() {
        assert_eq!(
            [1900, 2000, 2024, 2026].map(dates::is_leap),
            [false, true, true, false]
        );
        assert_eq!(dates::day_of_year(2026, 7, 15), 196);
        assert_eq!(dates::day_of_year(2024, 12, 31), 366);
        assert_eq!(dates::month_and_day(2024, 60), (2, 29));
        assert_eq!(dates::month_and_day(2026, 365), (12, 31));
        assert_eq!(dates::day_of_text(2026, "07-15"), Some(196));
        assert_eq!(dates::day_of_text(2026, "02-30"), None);
        assert_eq!(dates::day_of_text(2026, "7"), None);
        let seasons = [
            (59, 42.0),
            (100, 42.0),
            (200, 42.0),
            (300, 42.0),
            (340, 42.0),
            (100, -33.0),
        ]
        .map(|(day, latitude)| dates::season(day, latitude));
        assert_eq!(
            seasons,
            [
                Season::Winter,
                Season::Spring,
                Season::Summer,
                Season::Fall,
                Season::Winter,
                Season::Fall
            ]
        );
        for (day, latitude, want) in [
            (172, 42.4, 27197.27291339712),
            (355, 42.4, 16002.72708660288),
            (172, 80.0, 43200.0),
        ] {
            let got = dates::half_day_s(day, latitude);
            assert!(near(got, want, want), "day {day} at {latitude}: {got}");
        }
    }

    #[test]
    fn the_climate_reads_between_the_monthly_normals() {
        let course =
            Course::open(&local_data::workspace_testdata().join("courses/test-course")).unwrap();
        assert_eq!(climate::latitude_deg(&course), 45.0);
        assert_eq!(climate::altitude_m(&course), 240.0);
        for (year, day, want) in [
            (
                2026,
                200,
                [
                    14.924657534247,
                    26.924657534247,
                    0.7,
                    0.322580645161,
                    9.0,
                    5.061454830784,
                    2.8,
                ],
            ),
            (
                2024,
                3,
                [
                    -8.394520547945,
                    1.204109589041,
                    0.7,
                    0.322580645161,
                    9.0,
                    5.061454830784,
                    2.8,
                ],
            ),
        ] {
            let n = climate::on(&course, year, day);
            let got = [
                n.low_c,
                n.high_c,
                n.humidity,
                n.rain_chance,
                n.rain_mm,
                n.wind_from_rad,
                n.wind_mps,
            ];
            for (got, want) in got.iter().zip(want) {
                assert!(
                    (got - want).abs() < 1e-11,
                    "{year}-{day}: {got} against {want}"
                );
            }
        }
    }

    #[test]
    fn shapes_over_cells_are_the_references() {
        let (centre, radii, turn) = ground::covering_ellipse(
            &[
                Vec2::new(1.0, 2.0),
                Vec2::new(2.0, 2.0),
                Vec2::new(3.0, 2.5),
                Vec2::new(4.0, 3.5),
            ],
            1.0,
        );
        // The reference sums its points in single precision.
        for (got, want) in [
            (centre.x, 2.5),
            (centre.y, 2.5),
            (radii.x, 3.010306596756),
            (radii.y, 0.945377469063),
            (turn, 0.480035181203),
        ] {
            assert!((got - want).abs() < 1e-6, "{got} against {want}");
        }
        let cells = [(0, 0), (1, 0), (5, 5), (1, 1), (2, 2), (6, 5)];
        let groups = ground::groups(&cells);
        assert_eq!(
            groups,
            vec![
                vec![(0, 0), (1, 0), (1, 1)],
                vec![(5, 5), (6, 5)],
                vec![(2, 2)]
            ]
        );
        let points =
            |outline: Vec<Vec2>| outline.into_iter().map(|p| (p.x, p.y)).collect::<Vec<_>>();
        assert_eq!(
            points(ground::outline(&groups[0], Vec2::new(10.0, 20.0), 2.0)),
            [
                (9.0, 19.0),
                (13.0, 19.0),
                (13.0, 23.0),
                (11.0, 23.0),
                (11.0, 21.0),
                (9.0, 21.0)
            ]
        );
        let ring: Vec<(i32, i32)> = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .filter(|cell| *cell != (1, 1))
            .collect();
        assert_eq!(
            points(ground::outline(&ring, Vec2::default(), 1.0)),
            [(-0.5, -0.5), (2.5, -0.5), (2.5, 2.5), (-0.5, 2.5)],
            "a hole in the group is not cut out"
        );
        assert_eq!(
            points(ground::outline(
                &[(0, 0), (1, 1), (1, 0)],
                Vec2::default(),
                1.0
            )),
            [
                (-0.5, -0.5),
                (1.5, -0.5),
                (1.5, 1.5),
                (0.5, 1.5),
                (0.5, 0.5),
                (-0.5, 0.5)
            ]
        );
        let ellipse = ground::ellipse(Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.0), 0.5, 4);
        let want = [
            (2.755165, 1.958851),
            (0.520574, 1.877583),
            (-0.755165, 0.041149),
            (1.479426, 0.122417),
        ];
        for (got, want) in ellipse.iter().zip(want) {
            assert!(
                (got.x - want.0).abs() < 1e-6 && (got.y - want.1).abs() < 1e-6,
                "{got:?} against {want:?}"
            );
        }
    }
}
