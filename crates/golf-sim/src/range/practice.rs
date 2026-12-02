//! The practice world a range setup makes: the layout's surfaces, the chosen lie as a patch under
//! the ball, the chosen stance as a tilted pad, and the chosen weather as constant air.

use golf_sim_base::{Real, Surface, Vec2, Vec3};
use golf_sim_conditions::{grounds::PracticeGround, lies::BallLie, world::World};
use golf_sim_physics::{
    plane::{ConstantAir, PlaneGround},
    samplers::GroundSampler,
};

use super::setup::RangeSetup;

/// Half the side of the lie patch laid under the ball.
pub(super) const LIE_PATCH_M: Real = 2.0;
const PAD_FLAT_RADIUS_M: Real = 2.5;
pub(super) const PAD_BLEND_RADIUS_M: Real = 9.0;
/// Cells a side of the pad grid the view draws.
pub(super) const PAD_CELLS: usize = 36;

#[derive(Debug)]
pub(super) struct Practice {
    pub world: World<'static>,
    /// The stance pad's ground as the view draws it: heights at the cell corners and surfaces at
    /// the cell centres. Empty when the pad is flat.
    pub pad_heights: Vec<Real>,
    pub pad_surfaces: Vec<Surface>,
}

impl Practice {
    pub fn build(setup: &RangeSetup) -> Self {
        let mut plane = PlaneGround::new(setup.ground(Surface::Fairway), Vec3::ZERO);
        for area in &setup.layout().areas {
            plane.add_patch(
                area.rect.position,
                area.rect.end(),
                setup.ground(area.surface),
            );
        }
        let spot = setup.spot();
        plane.add_patch(
            Vec2::new(spot.x - LIE_PATCH_M, spot.z - LIE_PATCH_M),
            Vec2::new(spot.x + LIE_PATCH_M, spot.z + LIE_PATCH_M),
            setup.ground(setup.surface()),
        );
        let mut ground = PracticeGround::new(plane);
        let slope = setup.pad_slope();
        let (pad_heights, pad_surfaces) = if slope == Vec3::ZERO {
            (Vec::new(), Vec::new())
        } else {
            ground.tilt_pad(
                spot,
                slope,
                slope.length(),
                PAD_FLAT_RADIUS_M,
                PAD_BLEND_RADIUS_M,
            );
            sample_pad(&ground, spot)
        };
        let world = World::practice(
            ground,
            ConstantAir::new(setup.air()),
            BallLie::on(setup.surface(), setup.sit(), spot),
            Some(setup.layout().cup),
            0.0,
        );
        Self {
            world,
            pad_heights,
            pad_surfaces,
        }
    }
}

/// Samples the pad's ground for the view, so the drawn slope is the one the ball is played from.
fn sample_pad(ground: &PracticeGround, centre: Vec3) -> (Vec<Real>, Vec<Surface>) {
    let cell = 2.0 * PAD_BLEND_RADIUS_M / PAD_CELLS as Real;
    let corner = centre - Vec3::new(PAD_BLEND_RADIUS_M, 0.0, PAD_BLEND_RADIUS_M);
    let at = |column: Real, row: Real| {
        ground.sample_ground(corner.x + column * cell, corner.z + row * cell)
    };
    let grid = |cells: usize| {
        (0..cells).flat_map(move |row| (0..cells).map(move |column| (column as Real, row as Real)))
    };
    let corners = grid(PAD_CELLS + 1)
        .map(|(column, row)| at(column, row).height_m)
        .collect();
    let centres = grid(PAD_CELLS)
        .map(|(column, row)| at(column + 0.5, row + 0.5).surface)
        .collect();
    (corners, centres)
}
