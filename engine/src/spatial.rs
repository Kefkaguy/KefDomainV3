use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap},
};

use anyhow::{Result, ensure};
use glam::DVec3 as V;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Bounds {
    pub min: V,
    pub max: V,
}
impl Bounds {
    fn point(p: V) -> Self {
        Self { min: p, max: p }
    }
    fn union(self, b: Self) -> Self {
        Self {
            min: self.min.min(b.min),
            max: self.max.max(b.max),
        }
    }
    pub fn center(self) -> V {
        (self.min + self.max) * 0.5
    }
    fn half(self) -> V {
        (self.max - self.min) * 0.5
    }
    fn distance2(self, p: V) -> f64 {
        (self.min - p)
            .max(p - self.max)
            .max(V::ZERO)
            .length_squared()
    }
    fn contains(self, p: V) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }
    fn child(self, i: usize) -> Self {
        let c = self.center();
        let mut child = self;
        for axis in 0..3 {
            if i & (1 << axis) == 0 {
                child.max[axis] = c[axis];
            } else {
                child.min[axis] = c[axis];
            }
        }
        child
    }
}

#[derive(Deserialize, Serialize, Debug)]
pub struct Scene {
    pub name: String,
    pub digest: String,
    pub objects: Vec<Mesh>,
}

#[derive(Deserialize, Serialize, Debug)]
pub struct Mesh {
    pub name: String,
    pub vertices: Vec<V>,
    pub faces: Vec<[usize; 3]>,
    pub color: Option<[f64; 4]>,
    #[serde(default)]
    pub center_rays: Vec<[V; 2]>,
}

#[derive(Clone, Copy)]
struct Triangle {
    points: [V; 3],
    normal: V,
    object: usize,
}
impl Triangle {
    fn bounds(&self) -> Bounds {
        self.points
            .iter()
            .fold(Bounds::point(self.points[0]), |b, &p| {
                b.union(Bounds::point(p))
            })
    }

    // Closest point on the planar interior or on one of the three closed edges.
    fn closest(&self, p: V) -> V {
        let [a, b, c] = self.points;
        let q = p - self.normal * (p - a).dot(self.normal);
        if [(a, b), (b, c), (c, a)]
            .iter()
            .all(|&(u, v)| (v - u).cross(q - u).dot(self.normal) >= 0.0)
        {
            return q;
        }
        [(a, b), (b, c), (c, a)]
            .into_iter()
            .map(|(u, v)| {
                let edge = v - u;
                u + edge * ((p - u).dot(edge) / edge.length_squared()).clamp(0.0, 1.0)
            })
            .min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
            .unwrap_or(a)
    }

    fn ray(&self, origin: V, direction: V) -> Option<f64> {
        let [a, b, c] = self.points;
        let denominator = direction.dot(self.normal);
        if denominator >= -1e-10 {
            return None;
        }
        let distance = (a - origin).dot(self.normal) / denominator;
        if distance < 0.0 {
            return None;
        }
        let point = origin + direction * distance;
        [(a, b), (b, c), (c, a)]
            .iter()
            .all(|&(u, v)| {
                (v - u).cross(point - u).dot(self.normal) >= -1e-7 * (v - u).length_squared()
            })
            .then_some(distance)
    }
}

struct Node {
    bounds: Bounds,
    range: std::ops::Range<usize>,
    children: Option<Box<[Node; 2]>>,
}
impl Node {
    fn build(triangles: &mut [Triangle], start: usize) -> Self {
        let bounds = triangles
            .iter()
            .fold(triangles[0].bounds(), |b, t| b.union(t.bounds()));
        let range = start..start + triangles.len();
        let children = if triangles.len() > 8 {
            let half = bounds.half();
            let axis = if half.x >= half.y && half.x >= half.z {
                0
            } else if half.y >= half.z {
                1
            } else {
                2
            };
            let mid = triangles.len() / 2;
            triangles.select_nth_unstable_by(mid, |a, b| {
                a.bounds().center()[axis].total_cmp(&b.bounds().center()[axis])
            });
            let (left, right) = triangles.split_at_mut(mid);
            Some(Box::new([
                Self::build(left, start),
                Self::build(right, start + mid),
            ]))
        } else {
            None
        };
        Self {
            bounds,
            range,
            children,
        }
    }

    fn nearest(&self, triangles: &[Triangle], p: V, object: Option<usize>, best: &mut Option<Hit>) {
        let limit = best.as_ref().map_or(f64::INFINITY, |hit| hit.distance2);
        if self.bounds.distance2(p) > limit {
            return;
        }
        if let Some(children) = &self.children {
            let first =
                usize::from(children[1].bounds.distance2(p) < children[0].bounds.distance2(p));
            children[first].nearest(triangles, p, object, best);
            children[1 - first].nearest(triangles, p, object, best);
        } else {
            for &triangle in &triangles[self.range.clone()] {
                if object.is_some_and(|id| id != triangle.object) {
                    continue;
                }
                let point = triangle.closest(p);
                let distance2 = p.distance_squared(point);
                if best.as_ref().is_none_or(|hit| distance2 < hit.distance2) {
                    *best = Some(Hit {
                        triangle,
                        point,
                        distance2,
                    });
                }
            }
        }
    }

    fn has_detail(&self, triangles: &[Triangle], b: Bounds, normal: V) -> bool {
        if self.bounds.min.cmpgt(b.max).any() || self.bounds.max.cmplt(b.min).any() {
            return false;
        }
        if let Some(children) = &self.children {
            return children
                .iter()
                .any(|node| node.has_detail(triangles, b, normal));
        }
        triangles[self.range.clone()].iter().any(|t| {
            let bounds = t.bounds();
            t.normal.dot(normal) < 0.94
                && !bounds.min.cmpgt(b.max).any()
                && !bounds.max.cmplt(b.min).any()
        })
    }

    fn axis_ray(
        &self,
        triangles: &[Triangle],
        origin: V,
        direction: V,
        axis: usize,
        object: usize,
        best: &mut Option<Hit>,
    ) {
        for i in [(axis + 1) % 3, (axis + 2) % 3] {
            let eps = 1e-7 * self.bounds.half().max_element().max(1.0);
            if origin[i] < self.bounds.min[i] - eps || origin[i] > self.bounds.max[i] + eps {
                return;
            }
        }
        let entry = if direction[axis] > 0.0 {
            self.bounds.min[axis]
        } else {
            self.bounds.max[axis]
        };
        if best.as_ref().is_some_and(|hit| {
            let distance = (entry - origin[axis]) * direction[axis];
            distance > 0.0 && distance * distance >= hit.distance2
        }) {
            return;
        }
        if let Some(children) = &self.children {
            children
                .iter()
                .for_each(|node| node.axis_ray(triangles, origin, direction, axis, object, best));
        } else {
            for &triangle in &triangles[self.range.clone()] {
                if triangle.object != object {
                    continue;
                }
                if let Some(distance) = triangle.ray(origin, direction)
                    && best
                        .as_ref()
                        .is_none_or(|hit| distance * distance < hit.distance2)
                {
                    *best = Some(Hit {
                        triangle,
                        point: origin + direction * distance,
                        distance2: distance * distance,
                    });
                }
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Hit {
    triangle: Triangle,
    point: V,
    distance2: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Anchor {
    pub id: String,
    pub object: Option<usize>,
    pub label: String,
    pub point: V,
    pub normal: V,
    pub feature: &'static str,
}

#[derive(Serialize)]
pub struct Object {
    pub name: String,
    pub bounds: Bounds,
    pub triangles: usize,
    pub sharp_edges: usize,
    pub creases: usize,
}

#[derive(Clone, Serialize)]
pub struct Cell {
    pub center: V,
    pub size: f64,
    pub depth: usize,
    pub detail: bool,
    pub error_bound: f64,
    pub tolerance: f64,
}
struct Candidate {
    priority: f64,
    bounds: Bounds,
    cell: Cell,
}
impl PartialEq for Candidate {
    fn eq(&self, other: &Self) -> bool {
        self.priority.total_cmp(&other.priority).is_eq()
    }
}
impl Eq for Candidate {}
impl PartialOrd for Candidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Candidate {
    fn cmp(&self, other: &Self) -> Ordering {
        self.priority.total_cmp(&other.priority)
    }
}

#[derive(Serialize, Clone)]
pub struct Survey {
    pub visited: usize,
    pub cells: Vec<Cell>,
    pub depths: [usize; 17],
    pub satisfied: usize,
    pub unresolved: usize,
}

pub struct Index {
    triangles: Vec<Triangle>,
    tree: Option<Node>,
    pub objects: Vec<Object>,
    pub anchors: Vec<Anchor>,
    pub survey: Survey,
    pub bounds: Bounds,
}
pub const DIRECTIONS: [(&str, V); 6] = [
    ("right", V::X),
    ("left", V::NEG_X),
    ("back", V::Y),
    ("front", V::NEG_Y),
    ("top", V::Z),
    ("bottom", V::NEG_Z),
];

impl Index {
    pub fn new(scene: &Scene) -> Result<Self> {
        let mut triangles = Vec::new();
        let mut objects = Vec::new();
        let mut anchors = Vec::new();
        for mesh in &scene.objects {
            if mesh.faces.is_empty() {
                continue;
            }
            ensure!(
                mesh.vertices
                    .iter()
                    .all(|p| p.is_finite() && p.abs().max_element() <= 1e9),
                "Invalid mesh coordinates"
            );
            let id = objects.len();
            let start = triangles.len();
            let mut edges = HashMap::<[usize; 2], (V, Option<V>, usize)>::new();
            for &face in &mesh.faces {
                ensure!(
                    face.iter().all(|&i| i < mesh.vertices.len()),
                    "Invalid mesh indices"
                );
                let points = face.map(|i| mesh.vertices[i]);
                let cross = (points[1] - points[0]).cross(points[2] - points[0]);
                if cross.length_squared() <= 1e-28 {
                    continue;
                }
                let normal = cross.normalize();
                triangles.push(Triangle {
                    points,
                    normal,
                    object: id,
                });
                for [a, b] in [[face[0], face[1]], [face[1], face[2]], [face[2], face[0]]] {
                    let edge = [a.min(b), a.max(b)];
                    let entry = edges.entry(edge).or_insert((normal, None, 0));
                    entry.2 += 1;
                    if entry.2 == 2 {
                        entry.1 = Some(normal);
                    }
                }
            }
            if triangles.len() == start {
                continue;
            }
            let surface = &triangles[start..];
            let bounds = surface
                .iter()
                .fold(surface[0].bounds(), |b, t| b.union(t.bounds()));
            let mut feature_edges = edges
                .into_iter()
                .filter(|(_, (n, other, count))| {
                    *count != 2 || other.is_some_and(|right| n.dot(right) < 0.94)
                })
                .collect::<Vec<_>>();
            feature_edges.sort_by(|(a, _), (b, _)| {
                let length = |edge: &[usize; 2]| {
                    mesh.vertices[edge[0]].distance_squared(mesh.vertices[edge[1]])
                };
                length(b).total_cmp(&length(a)).then_with(|| a.cmp(b))
            });
            for (side, (direction, normal)) in DIRECTIONS.into_iter().enumerate() {
                let target = bounds.center() + bounds.half() * normal;
                let hit = surface
                    .iter()
                    .filter(|t| t.normal.dot(normal) > 0.1)
                    .map(|&triangle| {
                        let point = triangle.closest(target);
                        Hit {
                            triangle,
                            point,
                            distance2: point.distance_squared(target),
                        }
                    })
                    .min_by(|a, b| {
                        let score = |h: &Hit| {
                            h.distance2
                                + bounds.half().length_squared()
                                    * 0.1
                                    * (1.0 - h.triangle.normal.dot(normal))
                        };
                        score(a).total_cmp(&score(b))
                    });
                if let Some(hit) = hit {
                    anchors.push(Anchor {
                        id: format!("o{id}-{direction}"),
                        object: Some(id),
                        label: format!("{} {direction}", mesh.name),
                        point: hit.point,
                        normal: hit.triangle.normal,
                        feature: "surface",
                    });
                }
                if let Some(&[origin, direction_vec]) = mesh.center_rays.get(side)
                    && let Some((triangle, distance)) = surface
                        .iter()
                        .filter_map(|triangle| {
                            triangle.ray(origin, direction_vec).map(|d| (triangle, d))
                        })
                        .min_by(|(_, a), (_, b)| a.total_cmp(b))
                {
                    anchors.push(Anchor {
                        id: format!("o{id}-{direction}-center"),
                        object: Some(id),
                        label: format!("{} {direction} center", mesh.name),
                        point: origin + direction_vec * distance,
                        normal: triangle.normal,
                        feature: "surface center",
                    });
                }
            }
            let mut crease_count = 0;
            for (i, ([a, b], (normal, other, count))) in feature_edges.iter().enumerate() {
                let point = (mesh.vertices[*a] + mesh.vertices[*b]) * 0.5;
                let feature = match count {
                    1 => "boundary edge",
                    2 => "crease",
                    _ => "non-manifold edge",
                };
                if feature == "crease" {
                    crease_count += 1;
                }
                if i >= 8 && (feature != "crease" || crease_count > 24) {
                    continue;
                }
                let outward = (*normal + other.unwrap_or(*normal))
                    .try_normalize()
                    .unwrap_or(*normal);
                anchors.push(Anchor {
                    id: format!("o{id}-edge{}", i + 1),
                    object: Some(id),
                    label: format!("{} {feature} {}", mesh.name, i + 1),
                    point,
                    normal: outward,
                    feature,
                });
            }
            objects.push(Object {
                name: mesh.name.clone(),
                bounds,
                triangles: surface.len(),
                sharp_edges: feature_edges.len(),
                creases: crease_count,
            });
        }
        let tree = (!triangles.is_empty()).then(|| Node::build(&mut triangles, 0));
        let bounds = tree.as_ref().map_or(
            Bounds {
                min: V::splat(-1.0),
                max: V::ONE,
            },
            |n| n.bounds,
        );
        anchors.push(Anchor {
            id: "origin".into(),
            object: None,
            label: "Scene origin".into(),
            point: V::ZERO,
            normal: V::Z,
            feature: "datum",
        });
        if tree.is_some() {
            for (name, normal) in DIRECTIONS.into_iter().take(4) {
                anchors.push(Anchor {
                    id: format!("scene-{name}"),
                    object: None,
                    label: format!("Beyond scene {name}"),
                    point: bounds.center().with_z(0.0) + normal * bounds.half(),
                    normal,
                    feature: "scene envelope",
                });
            }
        }
        let mut index = Self {
            triangles,
            tree,
            objects,
            anchors,
            bounds,
            survey: Survey {
                visited: 0,
                cells: Vec::new(),
                depths: [0; 17],
                satisfied: 0,
                unresolved: 0,
            },
        };
        let tolerance = (bounds.half().max_element() / 12.0).max(1e-8);
        index.survey = index.survey(tolerance, 7_500, 16);
        Ok(index)
    }

    fn nearest(&self, point: V, object: Option<usize>) -> Option<Hit> {
        let mut hit = None;
        self.tree
            .as_ref()?
            .nearest(&self.triangles, point, object, &mut hit);
        hit
    }

    pub fn surface(&self, point: V, object: usize) -> Option<(V, V)> {
        self.nearest(point, Some(object))
            .map(|h| (h.point, h.triangle.normal))
    }

    pub fn relative_site(&self, object: usize, face: &str, uv: [f64; 2]) -> Option<Anchor> {
        if uv.iter().any(|p| !(-1.0..=1.0).contains(p)) {
            return None;
        }
        let tree = self.tree.as_ref()?;
        let mesh = self.objects.get(object)?;
        let side = DIRECTIONS.iter().position(|(name, _)| *name == face)?;
        let axis = side / 2;
        let normal = DIRECTIONS[side].1;
        let (u, v) = [(1, 2), (0, 2), (0, 1)][axis];
        let half = mesh.bounds.half();
        let mut origin =
            mesh.bounds.center() + normal * (half[axis] + half.max_element().max(1e-8));
        origin[u] += uv[0] * half[u];
        origin[v] += uv[1] * half[v];
        let mut hit = None;
        tree.axis_ray(&self.triangles, origin, -normal, axis, object, &mut hit);
        let hit = hit?;
        Some(Anchor {
            id: format!("o{object}-{face}-{}-{}", uv[0].to_bits(), uv[1].to_bits()),
            object: Some(object),
            label: format!("{} {face} ({:.3}, {:.3})", mesh.name, uv[0], uv[1]),
            point: hit.point,
            normal: hit.triangle.normal,
            feature: "surface sample",
        })
    }

    pub fn surface_sites(&self, object: usize) -> Vec<Anchor> {
        let (Some(tree), Some(mesh)) = (&self.tree, self.objects.get(object)) else {
            return Vec::new();
        };
        let mut sites = Vec::new();
        let bounds = mesh.bounds;
        let half = bounds.half();
        for (side, (direction, normal)) in DIRECTIONS.into_iter().enumerate() {
            let axis = side / 2;
            let (u, v) = [(1, 2), (0, 2), (0, 1)][axis];
            let sectors = match axis {
                0 => [
                    (1.0, 1.0, "back upper"),
                    (-1.0, 1.0, "front upper"),
                    (1.0, -1.0, "back lower"),
                    (-1.0, -1.0, "front lower"),
                ],
                1 => [
                    (1.0, 1.0, "right upper"),
                    (-1.0, 1.0, "left upper"),
                    (1.0, -1.0, "right lower"),
                    (-1.0, -1.0, "left lower"),
                ],
                _ => [
                    (1.0, 1.0, "back right"),
                    (-1.0, 1.0, "back left"),
                    (1.0, -1.0, "front right"),
                    (-1.0, -1.0, "front left"),
                ],
            };
            for (i, (a, b, sector)) in sectors.into_iter().enumerate() {
                if half[u] < 1e-10 || half[v] < 1e-10 {
                    continue;
                }
                let mut origin =
                    bounds.center() + normal * (half[axis] + half.max_element().max(1e-8));
                origin[u] += a * half[u] * 0.65;
                origin[v] += b * half[v] * 0.65;
                let mut hit = None;
                tree.axis_ray(&self.triangles, origin, -normal, axis, object, &mut hit);
                if let Some(hit) = hit {
                    sites.push(Anchor {
                        id: format!("o{object}-{direction}-{}", i + 1),
                        object: Some(object),
                        label: format!("{} {direction} {sector}", mesh.name),
                        point: hit.point,
                        normal: hit.triangle.normal,
                        feature: "surface sector",
                    });
                }
            }
        }
        sites
    }

    fn candidate(&self, bounds: Bounds, depth: usize, tolerance: f64) -> Option<Candidate> {
        let center = bounds.center();
        let radius = bounds.half().length();
        let hit = self.nearest(center, None)?;
        if hit.distance2.sqrt() > radius + 1e-10 {
            return None;
        }
        let detail = self
            .tree
            .as_ref()?
            .has_detail(&self.triangles, bounds, hit.triangle.normal);
        let tolerance = if detail { tolerance / 4.0 } else { tolerance };
        // Every point of the cell is at most this far from the measured sample.
        let error_bound = radius + hit.distance2.sqrt();
        let cell = Cell {
            center,
            size: bounds.half().x * 2.0,
            depth,
            detail,
            error_bound,
            tolerance,
        };
        Some(Candidate {
            priority: error_bound / tolerance,
            bounds,
            cell,
        })
    }

    pub fn survey(&self, tolerance: f64, budget: usize, max_depth: usize) -> Survey {
        let mut result = Survey {
            visited: 0,
            cells: Vec::new(),
            depths: [0; 17],
            satisfied: 0,
            unresolved: 0,
        };
        let half = self.bounds.half().max_element().max(1e-8) * 1.001;
        let root = Bounds {
            min: self.bounds.center() - V::splat(half),
            max: self.bounds.center() + V::splat(half),
        };
        let mut pending = BinaryHeap::new();
        if let Some(candidate) = self.candidate(root, 0, tolerance) {
            pending.push(candidate);
            result.visited = 1;
        }
        while let Some(candidate) = pending.pop() {
            let cell = candidate.cell;
            let satisfied = cell.error_bound <= cell.tolerance;
            if !satisfied && cell.depth < max_depth.min(16) && result.visited + 8 <= budget {
                for index in 0..8 {
                    if let Some(child) =
                        self.candidate(candidate.bounds.child(index), cell.depth + 1, tolerance)
                    {
                        pending.push(child);
                    }
                }
                result.visited += 8;
                continue;
            }
            result.depths[cell.depth] += 1;
            result.satisfied += usize::from(satisfied);
            result.unresolved += usize::from(!satisfied);
            result.cells.push(cell);
        }
        result
    }

    // Refine just the construction target. The point is exact on the source
    // triangle. Its cell radius separately certifies the localized sampling scale.
    pub fn localize(&self, anchor: &Anchor, precision: f64) -> (usize, f64) {
        let half = self.bounds.half().max_element().max(precision) * 1.001;
        let center = self.bounds.center();
        let mut cell = Bounds {
            min: center - V::splat(half),
            max: center + V::splat(half),
        };
        if !cell.contains(anchor.point) {
            cell = cell.union(Bounds::point(anchor.point));
        }
        let mut depth = 0;
        let limit = if anchor.feature.starts_with("surface") || anchor.object.is_none() {
            precision
        } else {
            precision / 4.0
        };
        let mut bound = cell.half().length() + cell.center().distance(anchor.point);
        while bound > limit && depth < 48 {
            let middle = cell.center();
            let child = (0..3).fold(0, |bits, i| {
                bits | (usize::from(anchor.point[i] >= middle[i]) << i)
            });
            cell = cell.child(child);
            bound = cell.half().length() + cell.center().distance(anchor.point);
            depth += 1;
        }
        (depth, bound)
    }
}
