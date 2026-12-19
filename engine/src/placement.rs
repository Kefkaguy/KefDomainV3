use anyhow::{Context, Result, bail, ensure};
use glam::{DQuat, DVec3 as V};
use serde::{Deserialize, Serialize};

use crate::{
    geometry::{self, Custom},
    spatial::{Anchor, Index},
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Box,
    Cylinder,
    Sphere,
    Cone,
    Lathe,
    Custom,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub segments: usize,
    pub points: Vec<[f64; 2]>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    pub roughness: f64,
    pub metallic: f64,
    #[serde(default)]
    pub emission: f64,
    #[serde(default)]
    pub transmission: f64,
    #[serde(default)]
    pub coat: f64,
    #[serde(default)]
    pub subsurface: f64,
    pub ior: Option<f64>,
    pub alpha: Option<f64>,
    pub texture: Option<Texture>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Texture {
    pub scale: f64,
    pub roughness_variation: f64,
    pub bump: f64,
    pub secondary_color: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Modifier {
    Bevel {
        width: f64,
        segments: usize,
    },
    Subdivision {
        levels: usize,
        smooth: bool,
    },
    Boolean {
        operation: BooleanOperation,
        operand: String,
    },
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BooleanOperation {
    Union,
    Intersect,
    Difference,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Repeat {
    pub count: usize,
    pub spacing: [f64; 2],
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    #[serde(default)]
    pub name: String,
    pub shape: Shape,
    #[serde(default)]
    pub anchor: String,
    pub width: f64,
    pub depth: Option<f64>,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub clearance: f64,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub end_anchor: Option<String>,
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub finish: Option<Finish>,
    #[serde(default)]
    pub yaw: f64,
    #[serde(default)]
    pub pitch: f64,
    #[serde(default)]
    pub roll: f64,
    pub segments: Option<usize>,
    pub rings: Option<usize>,
    pub custom: Option<Custom>,
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
    pub repeat: Option<Repeat>,
}

#[derive(Serialize)]
pub struct Geometry {
    pub vertices: Vec<V>,
    pub faces: Vec<Vec<usize>>,
}
#[derive(Serialize)]
pub struct Construction {
    pub geometry: Geometry,
    pub name: String,
    pub anchor: Anchor,
    pub center: V,
    pub normal: V,
    pub end: Option<V>,
    pub end_anchor: Option<Anchor>,
    pub depth: usize,
    pub radius_bound: f64,
    pub residual: f64,
    pub precision: f64,
    pub color: Option<[f64; 4]>,
    pub finish: Option<Finish>,
    pub modifiers: Vec<Modifier>,
    pub clearance: f64,
}

// Müller et al., section 3.3, equations 8 and 9. Zero weight pins a point.
fn project<const N: usize>(
    points: &mut [V; N],
    weights: [f64; N],
    gradients: [V; N],
    constraint: f64,
    stiffness: f64,
    iterations: i32,
    unilateral: bool,
) -> Result<()> {
    if (unilateral && constraint >= 0.0) || constraint == 0.0 {
        return Ok(());
    }
    let denominator = (0..N)
        .map(|i| weights[i] * gradients[i].length_squared())
        .sum::<f64>();
    ensure!(
        denominator.is_finite() && denominator > 0.0,
        "Unsatisfiable constraint with pinned or degenerate gradients"
    );
    let stiffness_step = 1.0 - (1.0 - stiffness).powf(1.0 / f64::from(iterations));
    let s = constraint / denominator;
    for i in 0..N {
        points[i] -= gradients[i] * (s * weights[i] * stiffness_step);
    }
    Ok(())
}

fn solve(anchor: V, normal: V, height: f64, clearance: f64, precision: f64) -> Result<(V, f64)> {
    let tangent = normal.any_orthonormal_vector();
    let bitangent = normal.cross(tangent);
    let axes = [
        (normal, height / 2.0 + clearance),
        (tangent, 0.0),
        (bitangent, 0.0),
    ];
    let mut points = [anchor + V::new(1.0, 0.5, 0.125), anchor];
    for _ in 0..8 {
        for (axis, target) in axes {
            let residual = (points[0] - points[1]).dot(axis) - target;
            project(
                &mut points,
                [1.0, 0.0],
                [axis, -axis],
                residual,
                1.0,
                8,
                false,
            )?;
        }
    }
    let residual = axes
        .into_iter()
        .map(|(axis, target)| ((points[0] - points[1]).dot(axis) - target).abs())
        .fold(0.0, f64::max);
    ensure!(
        residual <= precision,
        "PBD residual {residual:e} exceeds requested precision {precision:e}"
    );
    Ok((points[0], residual))
}

fn prism(sides: usize, radius_top: f64) -> Geometry {
    let mut vertices = Vec::with_capacity(sides * 2);
    let mut faces = Vec::with_capacity(sides + 2);
    let square_offset = if sides == 4 {
        std::f64::consts::FRAC_PI_4
    } else {
        0.0
    };
    let radius = if sides == 4 {
        std::f64::consts::FRAC_1_SQRT_2
    } else {
        0.5
    };
    for (z, r) in [(-0.5, radius), (0.5, radius * radius_top)] {
        if r == 0.0 {
            vertices.push(V::new(0.0, 0.0, z));
            continue;
        }
        for j in 0..sides {
            let a = square_offset + std::f64::consts::TAU * j as f64 / sides as f64;
            vertices.push(V::new(r * a.cos(), r * a.sin(), z));
        }
    }
    faces.push((0..sides).rev().collect());
    if radius_top > 0.0 {
        faces.push((sides..sides * 2).collect());
    }
    for i in 0..sides {
        let j = (i + 1) % sides;
        faces.push(if radius_top > 0.0 {
            vec![i, j, j + sides, i + sides]
        } else {
            vec![i, j, sides]
        });
    }
    Geometry { vertices, faces }
}

fn sphere(sides: usize, rings: usize) -> Geometry {
    let mut vertices = vec![V::NEG_Z * 0.5];
    let mut faces = Vec::new();
    for i in 1..rings {
        let latitude = std::f64::consts::PI * (i as f64 / rings as f64 - 0.5);
        for j in 0..sides {
            let t = std::f64::consts::TAU * j as f64 / sides as f64;
            vertices.push(
                V::new(
                    t.cos() * latitude.cos(),
                    t.sin() * latitude.cos(),
                    latitude.sin(),
                ) * 0.5,
            );
        }
    }
    let top = vertices.len();
    vertices.push(V::Z * 0.5);
    for j in 0..sides {
        let next = (j + 1) % sides;
        faces.push(vec![0, next + 1, j + 1]);
        for i in 0..rings - 2 {
            let a = 1 + i * sides;
            faces.push(vec![a + j, a + next, a + next + sides, a + j + sides]);
        }
        let a = 1 + (rings - 2) * sides;
        faces.push(vec![a + j, a + next, top]);
    }
    Geometry { vertices, faces }
}

fn lathe(profile: Profile) -> Result<Geometry> {
    let Profile { segments, points } = profile;
    let mut points = points;
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    ensure!(
        (8..=96).contains(&segments) && (3..=48).contains(&points.len()),
        "A lathe needs 3–48 profile points and 8–96 radial segments"
    );
    ensure!(
        points
            .iter()
            .all(|p| p[0].is_finite() && p[1].is_finite() && p[1] >= 0.0),
        "Profile coordinates must be finite with non-negative radius"
    );
    let min_h = points.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_h = points
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max);
    let max_r = points.iter().map(|p| p[1]).fold(0.0_f64, f64::max);
    ensure!(
        max_h > min_h && max_r > 0.0,
        "Profile must span a positive height and radius"
    );
    let span_h = max_h - min_h;
    for p in &mut points {
        p[0] = (p[0] - min_h) / span_h;
        p[1] /= max_r;
    }
    let edges = points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .collect::<Vec<_>>();
    let cross = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        (b[1] - a[1]) * (p[0] - a[0]) - (b[0] - a[0]) * (p[1] - a[1])
    };
    let intersects = |a, b, c, d| {
        let on = |x: [f64; 2], y: [f64; 2], p: [f64; 2]| {
            cross(x, y, p).abs() <= 1e-12
                && (0..2).all(|i| p[i] >= x[i].min(y[i]) - 1e-12 && p[i] <= x[i].max(y[i]) + 1e-12)
        };
        let opposite = |u: f64, v: f64| (u < -1e-12 && v > 1e-12) || (u > 1e-12 && v < -1e-12);
        on(a, b, c)
            || on(a, b, d)
            || on(c, d, a)
            || on(c, d, b)
            || (opposite(cross(a, b, c), cross(a, b, d))
                && opposite(cross(c, d, a), cross(c, d, b)))
    };
    for (i, &(a, b)) in edges.iter().enumerate() {
        ensure!(a != b, "Profile contains a repeated consecutive point");
        let (c, d) = edges[(i + 1) % edges.len()];
        ensure!(
            b == c
                && !(cross(a, b, d).abs() <= 1e-12
                    && (0..2).map(|k| (b[k] - a[k]) * (d[k] - b[k])).sum::<f64>() < 0.0),
            "Profile doubles back on itself"
        );
        for (j, &(c, d)) in edges.iter().enumerate().skip(i + 2) {
            if i == 0 && j == edges.len() - 1 {
                continue;
            }
            ensure!(
                !intersects(a, b, c, d),
                "Lathe profile crosses or touches itself"
            );
        }
    }
    let signed_area = edges
        .iter()
        .map(|&(a, b)| cross([0.0, 0.0], a, b))
        .sum::<f64>();
    ensure!(signed_area.abs() > 1e-12, "Lathe profile has no area");
    let mut vertices = Vec::new();
    let mut rings = Vec::new();
    for [height, radius] in points {
        let start = vertices.len();
        let count = if radius == 0.0 { 1 } else { segments };
        for i in 0..count {
            let angle = std::f64::consts::TAU * i as f64 / segments as f64;
            vertices.push(V::new(
                radius * 0.5 * angle.cos(),
                radius * 0.5 * angle.sin(),
                height - 0.5,
            ));
        }
        rings.push((start, count));
    }
    let mut faces = Vec::new();
    for i in 0..rings.len() {
        let (a, ac) = rings[i];
        let (b, bc) = rings[(i + 1) % rings.len()];
        if ac == 1 && bc == 1 {
            continue;
        }
        for j in 0..segments {
            let k = (j + 1) % segments;
            let mut face = match (ac, bc) {
                (1, _) => vec![a, b + k, b + j],
                (_, 1) => vec![a + j, a + k, b],
                _ => vec![a + j, a + k, b + k, b + j],
            };
            if signed_area < 0.0 {
                face.reverse();
            }
            faces.push(face);
        }
    }
    Ok(Geometry { vertices, faces })
}

pub fn color(value: &str) -> Result<[f64; 4]> {
    let hex = value
        .strip_prefix('#')
        .context("Color must be a six-digit hex value")?;
    ensure!(
        hex.len() == 6 && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "Color must be a six-digit hex value"
    );
    let rgb = u32::from_str_radix(hex, 16)?;
    let linear = |shift| {
        let s = f64::from((rgb >> shift) & 255u32) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    Ok([linear(16), linear(8), linear(0), 1.0])
}

impl Finish {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (0.0..=1.0).contains(&self.roughness)
                && (0.0..=1.0).contains(&self.metallic)
                && (0.0..=50.0).contains(&self.emission),
            "Material finish is outside the supported range"
        );
        ensure!(
            [self.transmission, self.coat, self.subsurface]
                .iter()
                .all(|x| (0.0..=1.0).contains(x))
                && self.ior.is_none_or(|n| (1.0..=4.0).contains(&n))
                && self.alpha.is_none_or(|n| (0.0..=1.0).contains(&n)),
            "Optical finish is outside the supported range"
        );
        if let Some(texture) = &self.texture {
            ensure!(
                (1e-4..=1e4).contains(&texture.scale)
                    && (0.0..=1.0).contains(&texture.bump)
                    && (0.0..=1.0).contains(&texture.roughness_variation),
                "Invalid procedural texture parameters"
            );
            if let Some(value) = texture.secondary_color.as_deref() {
                color(value)?;
            }
        }
        Ok(())
    }
}

pub fn construct(
    index: &Index,
    part: Part,
    precision: f64,
    sites: &[Anchor],
) -> Result<Construction> {
    let part_depth = part
        .depth
        .or_else(|| matches!(part.shape, Shape::Lathe).then_some(part.width))
        .context("A depth is required for this shape")?;
    ensure!(
        !part.name.trim().is_empty() && part.name.chars().count() <= 64,
        "Part name must contain 1–64 characters"
    );
    ensure!(
        [part.width, part_depth]
            .iter()
            .all(|x| x.is_finite() && (1e-6..=1e5).contains(x))
            && (part.end_anchor.is_some() || (1e-6..=1e5).contains(&part.height)),
        "Dimensions must be between 0.000001 and 100,000 Blender units"
    );
    ensure!(
        (0.0..=1e5).contains(&part.clearance),
        "Clearance is out of range"
    );
    ensure!(
        [part.yaw, part.pitch, part.roll]
            .iter()
            .all(|angle| (-360.0..=360.0).contains(angle)),
        "Orientation angles must be in degrees within ±360"
    );
    ensure!(
        part.end_anchor.is_none() || (part.pitch == 0.0 && part.roll == 0.0),
        "The two measured span endpoints define pitch and roll"
    );
    if let Some(finish) = &part.finish {
        finish.validate()?;
    }
    ensure!(
        matches!(part.shape, Shape::Lathe) == part.profile.is_some(),
        "A lathe requires a profile, which applies only to that shape"
    );
    ensure!(
        matches!(part.shape, Shape::Custom) == part.custom.is_some(),
        "Custom topology applies only to a custom shape"
    );
    let segments = part.segments.unwrap_or(32);
    let rings = part.rings.unwrap_or(16);
    ensure!(
        (3..=128).contains(&segments) && (2..=96).contains(&rings),
        "Radial resolution is outside the topology budget"
    );
    ensure!(
        part.rings.is_none() || matches!(part.shape, Shape::Sphere),
        "Only a sphere uses rings"
    );
    ensure!(
        part.segments.is_none()
            || matches!(part.shape, Shape::Cylinder | Shape::Cone | Shape::Sphere),
        "Segments apply to cylinder, cone and sphere geometry"
    );
    let anchor = index
        .anchors
        .iter()
        .chain(sites)
        .find(|a| a.id == part.anchor)
        .context("Anchor is absent from the current scene")?
        .clone();
    let (mut depth, mut radius_bound) = index.localize(&anchor, precision);
    let mut height = part.height;
    let mut normal = anchor.normal;
    let end_anchor = if let Some(id) = part.end_anchor {
        let end = index
            .anchors
            .iter()
            .chain(sites)
            .find(|a| a.id == id)
            .context("End anchor is absent from the current scene")?;
        let detail = index.localize(end, precision);
        depth = depth.max(detail.0);
        radius_bound = radius_bound.max(detail.1);
        let delta = end.point - anchor.point;
        normal = delta
            .try_normalize()
            .context("Span anchors must be distinct")?;
        height = delta.length() - 2.0 * part.clearance;
        ensure!(height > precision, "Span has no room after clearance");
        Some(end.clone())
    } else {
        None
    };
    let end = end_anchor.as_ref().map(|anchor| anchor.point);
    ensure!(
        radius_bound <= precision,
        "Adaptive XYZ could not reach the requested precision"
    );
    let (mut center, mut residual) =
        solve(anchor.point, normal, height, part.clearance, precision)?;
    if let Some(end) = end {
        residual = residual.max((center + normal * (height / 2.0 + part.clearance)).distance(end));
        ensure!(
            residual <= precision,
            "Span is outside its precision target"
        );
    }
    ensure!(part.modifiers.len() <= 5, "Modifier stack is too long");
    for modifier in &part.modifiers {
        match modifier {
            Modifier::Bevel { width, segments } => ensure!(
                width.is_finite()
                    && *width > 0.0
                    && *width < part.width.max(part_depth).max(height)
                    && (1..=8).contains(segments),
                "Invalid bevel width or segments"
            ),
            Modifier::Subdivision { levels, .. } => ensure!(
                (1..=2).contains(levels),
                "Subdivision levels must be between 1 and 2"
            ),
            Modifier::Boolean { operand, .. } => ensure!(
                index.objects.iter().any(|object| object.name == *operand),
                "Boolean operand must name an evaluated scene mesh"
            ),
        }
    }
    let mut geometry = match part.shape {
        Shape::Box => prism(4, 1.0),
        Shape::Cylinder => prism(segments, 1.0),
        Shape::Cone => prism(segments, 0.0),
        Shape::Sphere => sphere(segments, rings),
        Shape::Lathe => lathe(part.profile.context("Lathe profile is missing")?)?,
        Shape::Custom => geometry::build(part.custom.context("Custom topology is missing")?)?,
    };
    let rotation = DQuat::from_rotation_arc(V::Z, normal)
        * DQuat::from_euler(
            glam::EulerRot::ZYX,
            part.yaw.to_radians(),
            part.pitch.to_radians(),
            part.roll.to_radians(),
        );
    let scale = V::new(part.width, part_depth, height);
    if end.is_none()
        && (matches!(part.shape, Shape::Custom) || part.pitch != 0.0 || part.roll != 0.0)
    {
        let min = geometry
            .vertices
            .iter()
            .map(|p| (rotation * (*p * scale)).dot(normal))
            .fold(f64::INFINITY, f64::min);
        let mut support = V::ZERO;
        let mut count = 0;
        for &p in &geometry.vertices {
            let world = rotation * (p * scale);
            if (world.dot(normal) - min).abs() <= precision * 0.125 {
                support += world;
                count += 1;
            }
        }
        ensure!(count > 0, "No measurable support exists on this shape");
        let support = support / count as f64;
        let (placed, residual) = solve(anchor.point, normal, 0.0, part.clearance, precision)?;
        center = placed - support;
        ensure!(
            residual <= precision,
            "Tilted support could not be projected to the anchor"
        );
    }
    for p in &mut geometry.vertices {
        *p = center + rotation * (*p * scale);
        // Blender meshes use float32 coordinates. Do not certify an edit Blender cannot represent.
        ensure!(
            p.distance(p.as_vec3().as_dvec3()) + residual <= precision,
            "Blender mesh quantization would exceed this precision"
        );
    }
    if let Some(repeat) = part.repeat {
        ensure!(
            (2..=24).contains(&repeat.count)
                && end.is_none()
                && geometry.vertices.len() * repeat.count <= 25_000
                && geometry.faces.len() * repeat.count <= 30_000,
            "Invalid repetition count or mesh budget"
        );
        let direction =
            DQuat::from_rotation_arc(V::Z, normal) * DQuat::from_rotation_z(part.yaw.to_radians());
        let offset = direction * V::new(repeat.spacing[0], repeat.spacing[1], 0.0);
        ensure!(
            offset.is_finite() && offset.length() > precision,
            "Repetition spacing must be finite and nonzero"
        );
        let vertices = geometry.vertices.clone();
        let faces = geometry.faces.clone();
        for i in 1..repeat.count {
            let delta = offset * i as f64;
            if let Some(object) = anchor.object {
                let candidate = anchor.point + delta;
                let (point, copy_normal) = index
                    .surface(candidate, object)
                    .context("Repeated anchor left the surface")?;
                ensure!(
                    point.distance(candidate) <= precision && copy_normal.dot(normal) > 0.999,
                    "Repeated anchor is off the original contact plane"
                );
            }
            let start = geometry.vertices.len();
            for local in &vertices {
                let p = *local + delta;
                ensure!(
                    p.distance(p.as_vec3().as_dvec3()) + residual <= precision,
                    "Repeated mesh exceeds float32 tolerance"
                );
                geometry.vertices.push(p);
            }
            geometry.faces.extend(
                faces
                    .iter()
                    .map(|face| face.iter().map(|i| i + start).collect()),
            );
        }
    }
    if let Some(object) = anchor.object
        && anchor.feature.starts_with("surface")
    {
        let (measured, measured_normal) = index
            .surface(anchor.point, object)
            .context("Anchor surface disappeared")?;
        if measured.distance(anchor.point) > precision || measured_normal.dot(anchor.normal) < 0.0 {
            bail!("Construction anchor no longer matches its measured facet");
        }
    }
    Ok(Construction {
        geometry,
        name: part.name,
        anchor,
        center,
        normal,
        end,
        end_anchor,
        depth,
        radius_bound,
        residual,
        precision,
        color: part.color.as_deref().map(color).transpose()?,
        finish: part.finish,
        modifiers: part.modifiers,
        clearance: part.clearance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::{Mesh, Scene};
    use std::collections::{BTreeSet, HashMap};

    #[test]
    fn lathe_hollow_shell_and_solid_have_closed_consistent_winding() -> Result<()> {
        let solid = vec![[0., 0.], [0., 1.], [0.28, 0.48], [1., 0.83], [1., 0.]];
        let hollow = vec![
            [0., 0.4],
            [0., 0.78],
            [0.7, 1.],
            [1., 0.84],
            [1., 0.74],
            [0.7, 0.89],
            [0.12, 0.4],
        ];
        for points in [solid, hollow] {
            for reverse in [false, true] {
                let points = if reverse {
                    points.iter().rev().copied().collect()
                } else {
                    points.clone()
                };
                let geometry = lathe(Profile {
                    segments: 24,
                    points,
                })?;
                let mut edges = HashMap::<(usize, usize), (usize, i32)>::new();
                let mut volume = 0.0;
                for face in geometry.faces {
                    for i in 0..face.len() {
                        let a = face[i];
                        let b = face[(i + 1) % face.len()];
                        let winding = edges.entry((a.min(b), a.max(b))).or_default();
                        winding.0 += 1;
                        winding.1 += if a < b { 1 } else { -1 };
                    }
                    let origin = geometry.vertices[face[0]];
                    for pair in face[1..].windows(2) {
                        volume += origin
                            .dot(geometry.vertices[pair[0]].cross(geometry.vertices[pair[1]]))
                            / 6.0;
                    }
                }
                assert!(edges.values().all(|&winding| winding == (2, 0)));
                assert!(volume > 0.0);
            }
        }
        assert!(
            lathe(Profile {
                segments: 24,
                points: vec![[0., 0.], [1., 1.], [1., 0.], [0., 1.]]
            })
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn page_four_weighted_distance_and_pin() -> Result<()> {
        for weights in [[1.0, 3.0], [0.0, 3.0]] {
            let mut p = [V::ZERO, V::X * 8.0];
            let initial = p;
            let c = p[0].distance(p[1]) - 4.0;
            project(&mut p, weights, [V::NEG_X, V::X], c, 1.0, 1, false)?;
            assert!((p[0].distance(p[1]) - 4.0).abs() < 1e-12);
            assert!(
                ((p[0] - initial[0]) * weights[1] + (p[1] - initial[1]) * weights[0]).length()
                    < 1e-12
            );
        }
        let mut p = [V::ZERO];
        project(&mut p, [1.0], [V::Z], 1.0, 1.0, 1, true)?;
        assert_eq!(p[0], V::ZERO);
        project(&mut p, [1.0], [V::Z], -1.0, 1.0, 1, true)?;
        assert_eq!(p[0], V::Z);
        Ok(())
    }

    #[test]
    fn adaptive_xyz_places_512_targets_on_transformed_facets() -> Result<()> {
        let mut vertices = Vec::new();
        let mut faces = Vec::new();
        let mut targets = Vec::new();
        for panel in 0..8 {
            let rotation = DQuat::from_rotation_y(panel as f64 * 0.11)
                * DQuat::from_rotation_x(panel as f64 * -0.045);
            let shift = V::new(f64::from(panel) * 4.0, 0.25, 0.75);
            let scale = 1.0 + f64::from(panel) / 20.0;
            let map = |p| shift + rotation * (p * scale);
            let normal = rotation * V::Z;
            let start = vertices.len();
            vertices.extend([V::ZERO, V::X * 2.0, V::Y * 2.0, V::NEG_Z * 0.15].map(map));
            faces.extend(
                [[0, 1, 2], [1, 0, 3], [2, 1, 3], [0, 2, 3]].map(|face| face.map(|i| i + start)),
            );
            for y in 0..8 {
                for x in 0..8 {
                    let point = map(V::new(
                        0.15 + f64::from(x) * 0.09,
                        0.15 + f64::from(y) * 0.09,
                        0.0,
                    ));
                    targets.push((point, normal, 10f64.powi(-3 - (x + y + panel) % 3)));
                }
            }
        }
        let scene = Scene {
            name: "Precision benchmark".into(),
            digest: "test".into(),
            objects: vec![Mesh {
                name: "Facets".into(),
                vertices,
                faces,
                color: None,
                center_rays: Vec::new(),
            }],
        };
        let mut index = Index::new(&scene)?;
        let sites = index.surface_sites(0);
        assert!(!sites.is_empty());
        for site in sites {
            let (point, _) = index
                .surface(site.point, 0)
                .context("Sector did not land on a surface")?;
            assert!(point.distance(site.point) < 1e-10);
        }
        let survey = index.survey(0.18, 25_000, 12);
        assert!(survey.satisfied > 0);
        assert!(survey.depths.iter().filter(|&&count| count > 0).count() >= 3);
        let mut depths = BTreeSet::new();
        let mut largest_error: f64 = 0.0;
        for (id, (point, normal, tolerance)) in targets.into_iter().enumerate() {
            let (measured, measured_normal) = index
                .surface(point + normal * 0.025, 0)
                .context("No surface found")?;
            assert!(measured.distance(point) < 1e-10);
            assert!(measured_normal.distance(normal) < 1e-10);
            let anchor = Anchor {
                id: format!("target-{id}"),
                object: Some(0),
                label: "Measured test point".into(),
                point: measured,
                normal: measured_normal,
                feature: "surface",
            };
            index.anchors.push(anchor.clone());
            let placed = construct(
                &index,
                Part {
                    name: format!("Part {id}"),
                    shape: Shape::Box,
                    anchor: anchor.id,
                    width: 0.04,
                    depth: Some(0.02),
                    height: 0.1,
                    clearance: 0.0,
                    color: None,
                    end_anchor: None,
                    profile: None,
                    finish: None,
                    yaw: 0.0,
                    pitch: 0.0,
                    roll: 0.0,
                    segments: None,
                    rings: None,
                    custom: None,
                    modifiers: Vec::new(),
                    repeat: None,
                },
                tolerance,
                &[],
            )?;
            index.anchors.pop();
            let blender_base = placed
                .geometry
                .vertices
                .iter()
                .take(4)
                .map(|p| p.as_vec3().as_dvec3())
                .sum::<V>()
                / 4.0;
            assert!(blender_base.distance(point) <= tolerance);
            assert!(placed.radius_bound <= tolerance);
            assert!(placed.residual <= tolerance);
            largest_error = largest_error.max(blender_base.distance(point));
            depths.insert(placed.depth);
        }
        assert!(depths.len() >= 3);
        println!(
            "512/512 construction targets satisfied; local depths {depths:?}; max float32 base error {largest_error:.3e}"
        );
        Ok(())
    }

    #[test]
    fn coordinates_cannot_be_supplied_by_the_model() {
        let action = serde_json::json!({
            "name":"Rejected","shape":"box","anchor":"origin","width":1.0,"depth":1.0,"height":1.0,
            "location":[0.0,0.0,0.0]
        });
        assert!(serde_json::from_value::<Part>(action).is_err());
    }
}
