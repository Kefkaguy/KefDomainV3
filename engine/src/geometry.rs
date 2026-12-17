use anyhow::{Result, ensure};
use glam::{DVec2 as P, DVec3 as V};
use serde::{Deserialize, Serialize};

use crate::placement::Geometry;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Custom {
    Mesh {
        vertices: Vec<V>,
        faces: Vec<Vec<usize>>,
    },
    Extrude {
        outline: Vec<P>,
    },
    Inset {
        outline: Vec<P>,
        margin: f64,
    },
    Loft {
        sections: Vec<Section>,
    },
    Sweep {
        path: Vec<V>,
        section: Vec<P>,
    },
    CurveSweep {
        curves: Vec<[V; 4]>,
        steps: usize,
        section: Vec<P>,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub z: f64,
    pub outline: Vec<P>,
}

fn cross(a: P, b: P, c: P) -> f64 {
    (b - a).perp_dot(c - a)
}

fn open_loop(mut points: Vec<P>) -> Vec<P> {
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

fn polygon(points: &[P]) -> Result<bool> {
    ensure!(
        (3..=128).contains(&points.len()) && points.iter().all(|p| p.is_finite()),
        "Polygon requires 3?128 finite points"
    );
    let mut area = 0.0;
    for (i, &a) in points.iter().enumerate() {
        let j = (i + 1) % points.len();
        let b = points[j];
        ensure!(
            a.distance_squared(b) > 1e-20,
            "Polygon has coincident edge vertices"
        );
        area += a.perp_dot(b);
        for k in (i + 2)..points.len() {
            if i == 0 && k == points.len() - 1 {
                continue;
            }
            let c = points[k];
            let d = points[(k + 1) % points.len()];
            let on = |p: P, q: P, r: P| {
                cross(p, q, r).abs() < 1e-10
                    && r.cmpge(p.min(q) - P::splat(1e-10)).all()
                    && r.cmple(p.max(q) + P::splat(1e-10)).all()
            };
            let crosses =
                cross(a, b, c) * cross(a, b, d) < 0.0 && cross(c, d, a) * cross(c, d, b) < 0.0;
            ensure!(
                !crosses && !on(a, b, c) && !on(a, b, d) && !on(c, d, a) && !on(c, d, b),
                "Polygon crosses or touches itself"
            );
        }
    }
    ensure!(area.abs() > 1e-12, "Polygon has no area");
    Ok(area > 0.0)
}

fn caps_and_sides(vertices: Vec<V>, ring_count: usize, size: usize, outward: bool) -> Geometry {
    let mut faces = vec![(0..size).rev().collect::<Vec<_>>()];
    for i in 0..ring_count - 1 {
        let start = i * size;
        for j in 0..size {
            let next = (j + 1) % size;
            faces.push(vec![
                start + j,
                start + next,
                start + size + next,
                start + size + j,
            ]);
        }
    }
    faces.push(((ring_count - 1) * size..ring_count * size).collect());
    if !outward {
        for face in &mut faces {
            face.reverse();
        }
    }
    Geometry { vertices, faces }
}

fn loft(mut sections: Vec<Section>) -> Result<Geometry> {
    ensure!(
        (2..=96).contains(&sections.len()),
        "A loft needs 2?96 ordered sections"
    );
    for section in &mut sections {
        section.outline = open_loop(std::mem::take(&mut section.outline));
    }
    let size = sections[0].outline.len();
    let outward = polygon(&sections[0].outline)?;
    let mut previous = f64::NEG_INFINITY;
    let mut vertices = Vec::with_capacity(size * sections.len());
    for section in &sections {
        ensure!(
            section.z.is_finite() && section.z > previous,
            "Loft heights must increase"
        );
        ensure!(
            section.outline.len() == size,
            "Loft outlines must have matching vertex counts"
        );
        ensure!(
            polygon(&section.outline)? == outward,
            "Loft outlines must use matching winding"
        );
        previous = section.z;
        vertices.extend(section.outline.iter().map(|p| p.extend(section.z)));
    }
    Ok(caps_and_sides(vertices, sections.len(), size, outward))
}

fn sweep(path: Vec<V>, section: Vec<P>) -> Result<Geometry> {
    let section = open_loop(section);
    ensure!(
        (2..=192).contains(&path.len()) && path.iter().all(|p| p.is_finite()),
        "Sweep needs 2?192 finite path points"
    );
    let outward = polygon(&section)?;
    let mut axes = Vec::with_capacity(path.len() - 1);
    for segment in path.windows(2) {
        axes.push(
            (segment[1] - segment[0])
                .try_normalize()
                .ok_or_else(|| anyhow::anyhow!("Sweep has a repeated path point"))?,
        );
    }
    let mut normal = axes[0].any_orthonormal_vector();
    let mut previous = axes[0];
    let mut vertices = Vec::with_capacity(path.len() * section.len());
    for (i, &point) in path.iter().enumerate() {
        let tangent = if i == 0 {
            axes[0]
        } else if i == path.len() - 1 {
            axes[i - 1]
        } else {
            (axes[i - 1] + axes[i])
                .try_normalize()
                .ok_or_else(|| anyhow::anyhow!("Sweep path reverses at a point"))?
        };
        normal = glam::DQuat::from_rotation_arc(previous, tangent) * normal;
        let bitangent = tangent.cross(normal);
        vertices.extend(
            section
                .iter()
                .map(|p| point + normal * p.x + bitangent * p.y),
        );
        previous = tangent;
    }
    Ok(caps_and_sides(vertices, path.len(), section.len(), outward))
}

fn inset(outline: Vec<P>, margin: f64) -> Result<Geometry> {
    let outline = open_loop(outline);
    let ccw = polygon(&outline)?;
    ensure!(
        margin.is_finite() && margin > 0.0,
        "Inset margin must be positive"
    );
    let n = outline.len();
    let sign = if ccw { 1.0 } else { -1.0 };
    let inset = (0..n)
        .map(|i| {
            let p = outline[i];
            let a = (p - outline[(i + n - 1) % n]).normalize().perp() * sign;
            let b = (outline[(i + 1) % n] - p).normalize().perp() * sign;
            let denominator = 1.0 + a.dot(b);
            ensure!(denominator > 1e-10, "Inset corner reverses");
            Ok(p + (a + b) * (margin / denominator))
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        polygon(&inset)? == ccw,
        "Inset exceeds the available outline"
    );
    ensure!(
        outline
            .iter()
            .zip(&inset)
            .zip(
                outline
                    .iter()
                    .cycle()
                    .skip(1)
                    .zip(inset.iter().cycle().skip(1))
            )
            .all(|((&a, &q), (&b, &r))| (r - q).dot(b - a) > 0.0),
        "Inset collapses an edge"
    );
    let vertices = outline
        .iter()
        .map(|p| p.extend(0.0))
        .chain(outline.iter().map(|p| p.extend(1.0)))
        .chain(inset.iter().map(|p| p.extend(1.0)))
        .collect();
    Ok(caps_and_sides(vertices, 3, n, ccw))
}

pub fn build(custom: Custom) -> Result<Geometry> {
    let closed = !matches!(custom, Custom::Mesh { .. });
    let mut geometry = match custom {
        Custom::Mesh { vertices, faces } => Geometry { vertices, faces },
        Custom::Extrude { outline } => loft(vec![
            Section {
                z: 0.0,
                outline: outline.clone(),
            },
            Section { z: 1.0, outline },
        ])?,
        Custom::Inset { outline, margin } => inset(outline, margin)?,
        Custom::Loft { sections } => loft(sections)?,
        Custom::Sweep { path, section } => sweep(path, section)?,
        Custom::CurveSweep {
            curves,
            steps,
            section,
        } => {
            ensure!(
                !curves.is_empty() && (2..=64).contains(&steps) && curves.len() * steps < 192,
                "Curve sweep exceeds the path budget"
            );
            let mut path = vec![curves[0][0]];
            for [a, b, c, d] in curves {
                ensure!(
                    path.last().is_some_and(|p| p.distance(a) < 1e-9),
                    "Bezier segments must share endpoints"
                );
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    path.push(
                        a.lerp(b, t)
                            .lerp(b.lerp(c, t), t)
                            .lerp(b.lerp(c, t).lerp(c.lerp(d, t), t), t),
                    );
                }
            }
            sweep(path, section)?
        }
    };
    validate(&geometry, closed)?;
    let (min, max) = geometry.vertices.iter().copied().fold(
        (V::splat(f64::INFINITY), V::splat(f64::NEG_INFINITY)),
        |(min, max), p| (min.min(p), max.max(p)),
    );
    let extent = max - min;
    ensure!(
        extent.cmpgt(V::splat(1e-10)).bitmask().count_ones() >= 2,
        "Geometry must have measurable area"
    );
    for p in &mut geometry.vertices {
        *p = (*p - (min + max) * 0.5) / extent.max(V::splat(1e-10));
    }
    Ok(geometry)
}

pub fn validate(geometry: &Geometry, closed: bool) -> Result<()> {
    use std::collections::{HashMap, HashSet};
    let vertices = &geometry.vertices;
    ensure!(
        (3..=25_000).contains(&vertices.len()) && (1..=30_000).contains(&geometry.faces.len()),
        "Mesh exceeds the topology budget or has too few elements"
    );
    ensure!(
        vertices
            .iter()
            .all(|p| p.is_finite() && p.abs().max_element() <= 1e6),
        "Mesh has invalid local vertices"
    );
    let mut edges = HashMap::<(usize, usize), (u8, i8)>::new();
    let mut used = HashSet::new();
    for face in &geometry.faces {
        ensure!(
            (3..=128).contains(&face.len())
                && face.iter().all(|&i| i < vertices.len())
                && face.iter().copied().collect::<HashSet<_>>().len() == face.len(),
            "Face contains invalid or repeated indices"
        );
        let mut normal = V::ZERO;
        let origin = vertices[face[0]];
        for i in 0..face.len() {
            let a = face[i];
            let b = face[(i + 1) % face.len()];
            used.insert(a);
            ensure!(
                vertices[a].distance_squared(vertices[b]) > 1e-22,
                "Face has a collapsed edge"
            );
            normal += (vertices[a] - origin).cross(vertices[b] - origin);
            let entry = edges.entry((a.min(b), a.max(b))).or_default();
            ensure!(entry.0 < 2, "Mesh has a non-manifold edge");
            entry.0 += 1;
            entry.1 += if a < b { 1 } else { -1 };
        }
        ensure!(
            normal.length_squared() > 1e-24,
            "Mesh has a degenerate face"
        );
    }
    ensure!(
        used.len() == vertices.len()
            && edges
                .values()
                .all(|&(count, winding)| (count == 2 && winding == 0) || (!closed && count == 1)),
        "Mesh must have consistent face winding and use every vertex. Generated solids must also be closed"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generators_produce_closed_meshes_from_mixed_geometry() -> Result<()> {
        let outline = vec![P::ZERO, P::X, P::ONE, P::Y];
        assert_eq!(
            build(Custom::Extrude {
                outline: outline.clone()
            })?
            .vertices
            .len(),
            8
        );
        assert_eq!(
            build(Custom::Loft {
                sections: vec![
                    Section {
                        z: 0.,
                        outline: outline.clone()
                    },
                    Section {
                        z: 1.,
                        outline: outline.iter().map(|p| *p * 0.6).collect()
                    }
                ]
            })?
            .vertices
            .len(),
            8
        );
        assert_eq!(
            build(Custom::Sweep {
                path: vec![V::ZERO, V::Z, V::new(1., 0., 2.)],
                section: outline.iter().map(|p| *p * 0.1).collect()
            })?
            .vertices
            .len(),
            12
        );
        assert!(
            build(Custom::Extrude {
                outline: vec![P::ZERO, P::ONE, P::Y, P::X]
            })
            .is_err()
        );
        Ok(())
    }
}
