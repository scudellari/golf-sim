//! One layer of numbers over the course plan, as the course analysis stores it.

use golf_sim_base::{
    Error, Real, Vec2,
    num::{clampf, lerpf, roundi},
    variant::{Components, Dict, FloatWidth, Variant},
};

/// Node (i, j) sits at plan point `origin + (i, j) * cell_m`, where a plan point is (x, z) in
/// world metres. A value: built once and not changed afterwards.
#[derive(Clone, Debug, PartialEq)]
pub struct Raster {
    pub origin: Vec2,
    pub cell_m: Real,
    /// Nodes along x and along z, each at least 2.
    pub size: [i32; 2],
    /// Single-precision values, row by row.
    pub values: Vec<Real>,
}

impl Raster {
    /// The value of the node nearest `p`, held at the edges.
    pub fn nearest(&self, p: Vec2) -> Real {
        let [width, height] = self.size.map(i64::from);
        if width < 1 || height < 1 {
            return 0.0;
        }
        let i = roundi((p.x - self.origin.x) / self.cell_m).clamp(0, width - 1);
        let j = roundi((p.y - self.origin.y) / self.cell_m).clamp(0, height - 1);
        usize::try_from(j * width + i)
            .ok()
            .and_then(|at| self.values.get(at).copied())
            .unwrap_or(0.0)
    }

    /// The value at `p`, interpolated between the four nodes around it and held at the edges.
    pub fn sample(&self, p: Vec2) -> Real {
        let [width, height] = self.size.map(|n| usize::try_from(n).unwrap_or(0));
        let gx = clampf(
            (p.x - self.origin.x) / self.cell_m,
            0.0,
            width as Real - 1.0,
        );
        let gz = clampf(
            (p.y - self.origin.y) / self.cell_m,
            0.0,
            height as Real - 1.0,
        );
        let i = (gx as usize).min(width.saturating_sub(2));
        let j = (gz as usize).min(height.saturating_sub(2));
        let tx = gx - i as Real;
        let tz = gz - j as Real;
        let at = j * width + i;
        let value = |index: usize| self.values.get(index).copied().unwrap_or(0.0);
        let top = lerpf(value(at), value(at + 1), tx);
        let bottom = lerpf(value(at + width), value(at + width + 1), tx);
        lerpf(top, bottom, tz)
    }

    pub(crate) fn from_variant(value: &Variant, path: &str) -> Result<Self, Error> {
        let malformed = |message: &str| Error::Malformed {
            path: path.into(),
            message: message.into(),
        };
        let dict = value
            .as_dict()
            .ok_or_else(|| malformed("expected a raster dictionary"))?;
        let (
            Some(Variant::Vector2(origin)),
            Some(Variant::Float(cell_m)),
            Some(Variant::Vector2i(size)),
            Some(Variant::PackedFloat32Array(values)),
        ) = (
            dict.get("origin"),
            dict.get("cell_m"),
            dict.get("size"),
            dict.get("values"),
        )
        else {
            return Err(malformed(
                "expected origin, cell_m, size and single-precision values",
            ));
        };
        let nodes = match size.map(usize::try_from) {
            [Ok(width), Ok(height)] if width >= 2 && height >= 2 => Some(width * height),
            _ => None,
        };
        if nodes != Some(values.len()) || cell_m.value() <= 0.0 {
            return Err(malformed(
                "a raster needs 2 by 2 nodes or more, a value for each, and a positive cell",
            ));
        }
        let [x, y] = origin.values;
        Ok(Self {
            origin: Vec2::new(x, y),
            cell_m: cell_m.value(),
            size: *size,
            values: values.clone(),
        })
    }

    pub(crate) fn to_variant(&self) -> Variant {
        Variant::Dict(Dict::new(vec![
            ("origin".into(), vector2(self.origin)),
            ("cell_m".into(), self.cell_m.into()),
            ("size".into(), Variant::Vector2i(self.size)),
            (
                "values".into(),
                Variant::PackedFloat32Array(self.values.clone()),
            ),
        ]))
    }
}

/// A plan point as the engine stores it, in single precision.
pub(crate) fn vector2(p: Vec2) -> Variant {
    Variant::Vector2(Components {
        values: [p.x, p.y],
        width: FloatWidth::Single,
    })
}
