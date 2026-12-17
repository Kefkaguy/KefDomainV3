use anyhow::{Context, Result, bail, ensure};
use glam::{DQuat, DVec3 as V};
use serde::{Deserialize, Serialize};

use crate::spatial::{Anchor, Index};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Box,
    Cylinder,
    Sphere,
    Cone,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    pub shape: Shape,
    pub anchor: String,
    pub width: f64,
    pub depth: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub clearance: f64,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub end_anchor: Option<String>,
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
    pub color: [f64; 4],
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

fn sphere() -> Geometry {
    const SIDES: usize = 32;
    const RINGS: usize = 16;
    let mut vertices = vec![V::NEG_Z * 0.5];
    let mut faces = Vec::new();
    for i in 1..RINGS {
        let latitude = std::f64::consts::PI * (i as f64 / RINGS as f64 - 0.5);
        for j in 0..SIDES {
            let t = std::f64::consts::TAU * j as f64 / SIDES as f64;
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
    for j in 0..SIDES {
        let next = (j + 1) % SIDES;
        faces.push(vec![0, next + 1, j + 1]);
        for i in 0..RINGS - 2 {
            let a = 1 + i * SIDES;
            faces.push(vec![a + j, a + next, a + next + SIDES, a + j + SIDES]);
        }
        let a = 1 + (RINGS - 2) * SIDES;
        faces.push(vec![a + j, a + next, top]);
    }
    Geometry { vertices, faces }
}

fn color(value: Option<&str>) -> Result<[f64; 4]> {
    let value = value.unwrap_or("#8baedc");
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

pub fn construct(
    index: &Index,
    part: Part,
    precision: f64,
    sites: &[Anchor],
) -> Result<Construction> {
    ensure!(
        !part.name.trim().is_empty() && part.name.chars().count() <= 64,
        "Part name must contain 1–64 characters"
    );
    ensure!(
        [part.width, part.depth]
            .iter()
            .all(|x| x.is_finite() && (1e-6..=1e5).contains(x))
            && (part.end_anchor.is_some() || (1e-6..=1e5).contains(&part.height)),
        "Dimensions must be between 0.000001 and 100,000 Blender units"
    );
    ensure!(
        (0.0..=1e5).contains(&part.clearance),
        "Clearance is out of range"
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
    let (center, mut residual) = solve(anchor.point, normal, height, part.clearance, precision)?;
    if let Some(end) = end {
        residual = residual.max((center + normal * (height / 2.0 + part.clearance)).distance(end));
        ensure!(
            residual <= precision,
            "Span is outside its precision target"
        );
    }
    let mut geometry = match part.shape {
        Shape::Box => prism(4, 1.0),
        Shape::Cylinder => prism(32, 1.0),
        Shape::Cone => prism(32, 0.0),
        Shape::Sphere => sphere(),
    };
    let rotation = DQuat::from_rotation_arc(V::Z, normal);
    let scale = V::new(part.width, part.depth, height);
    for p in &mut geometry.vertices {
        *p = center + rotation * (*p * scale);
        // Blender meshes use float32 coordinates. Do not certify an edit Blender cannot represent.
        ensure!(
            p.distance(p.as_vec3().as_dvec3()) + residual <= precision,
            "Blender mesh quantization would exceed this precision"
        );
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
        color: color(part.color.as_deref())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::{Mesh, Scene};
    use std::collections::BTreeSet;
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
                    depth: 0.02,
                    height: 0.1,
                    clearance: 0.0,
                    color: None,
                    end_anchor: None,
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
