//! `GolfCourse`: the queries a view makes to place or pick things, and the payload it draws from.

use std::{cell::OnceCell, path::PathBuf, sync::Arc};

use godot::prelude::*;
use golf_sim::{
    base::container::Manifest,
    conditions::{analysis::value::CourseAnalysis, generate},
    course::{course::Course, obstacles::ObstacleIndex},
};

use crate::{
    convert::{fields, vec2, vec3, vector3},
    log,
};

const RAY_MAX_M: f64 = 1500.0;

/// A baked course, opened from its bundle folder. A session plays on it, so the views and the
/// session share one copy of the course.
#[derive(GodotClass)]
#[class(no_init, base = RefCounted)]
pub struct GolfCourse {
    /// The obstacle index of `ray_hit`, built on the first ray. It borrows `course`, so it is
    /// declared first and drops first.
    obstacles: OnceCell<ObstacleIndex<'static>>,
    dir: PathBuf,
    course: Arc<Course>,
    /// The course's analysis, made the first time a generated day needs it.
    analysis: OnceCell<Arc<CourseAnalysis>>,
}

impl GolfCourse {
    pub(crate) fn course(&self) -> &Arc<Course> {
        &self.course
    }

    fn obstacles(&self) -> &ObstacleIndex<'static> {
        self.obstacles.get_or_init(|| {
            // SAFETY: the Arc keeps the course at one address for as long as this object lives,
            // `course` is never replaced, and the index drops before it.
            let course: &'static Course = unsafe { &*Arc::as_ptr(&self.course) };
            course.obstacles()
        })
    }

    pub(crate) fn analysis(&self) -> Arc<CourseAnalysis> {
        Arc::clone(
            self.analysis
                .get_or_init(|| Arc::new(generate::analyze(&self.course))),
        )
    }
}

#[godot_api]
impl GolfCourse {
    /// The course of a bundle folder, or null with an error in the log.
    #[func]
    fn open(dir: GString) -> Option<Gd<Self>> {
        log::install();
        let dir = PathBuf::from(dir.to_string());
        match Course::open(&dir) {
            Ok(course) => Some(Gd::from_object(Self {
                obstacles: OnceCell::new(),
                dir,
                course,
                analysis: OnceCell::new(),
            })),
            Err(error) => {
                log::refused(&format!("GolfCourse.open {}: {error}", dir.display()));
                None
            }
        }
    }

    #[func]
    fn revision(&self) -> GString {
        self.course.revision().into()
    }

    /// The ground at a plan point (x, z): x is its height, y and z its rise per metre along x
    /// and along z.
    #[func]
    fn ground_at(&self, point: Vector2) -> Vector3 {
        vector3(self.course.ground_at(vec2(point)))
    }

    #[func]
    fn height_at(&self, position: Vector3) -> f64 {
        self.course.height_at(vec3(position))
    }

    /// The ground material under a position as a dictionary of its fields, or null beyond every
    /// surface tile.
    #[func]
    fn material_at(&self, position: Vector3) -> Variant {
        self.course
            .material_at(vec3(position))
            .map_or_else(Variant::nil, |material| {
                fields! {
                    "id" => material.id.clone(),
                    "kind" => material.kind as i64,
                    "grass_height_m" => material.grass_height_m,
                    "grass_density" => material.grass_density,
                    "grass" => material.grass.clone(),
                    "soil" => material.soil.clone(),
                    "drainage" => material.drainage.clone(),
                }
                .to_variant()
            })
    }

    /// The index of the material at a plan point, or -1 beyond every surface tile.
    #[func]
    fn material_index_at(&self, point: Vector2) -> i64 {
        self.course
            .material_index_at(vec2(point))
            .map_or(-1, |material| i64::from(material.0))
    }

    /// The rules zone under a position: in play, a penalty area, or out of bounds, in that order.
    #[func]
    fn zone_at(&self, position: Vector3) -> i64 {
        self.course.zone_map().zone_at(vec3(position)) as i64
    }

    /// The first point a ray meets on the course, or Vector3.INF when it meets nothing within
    /// `max_m`. A negative `max_m` takes 1500 m.
    #[func]
    fn ray_hit(&self, origin: Vector3, direction: Vector3, max_m: f64) -> Vector3 {
        let max_m = if max_m < 0.0 { RAY_MAX_M } else { max_m };
        self.obstacles()
            .ray_hit(vec3(origin), vec3(direction), max_m)
            .map_or(Vector3::INF, vector3)
    }

    /// The bundle's decompressed payload, for `bytes_to_var`: the drawing data, untouched.
    #[func]
    fn payload(&self) -> PackedByteArray {
        match Manifest::read(&self.dir).and_then(|manifest| manifest.read_payload(&self.dir)) {
            Ok(bytes) => PackedByteArray::from(bytes.as_slice()),
            Err(error) => {
                log::refused(&format!("GolfCourse.payload: {error}"));
                PackedByteArray::new()
            }
        }
    }
}
