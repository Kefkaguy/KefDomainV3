use anyhow::{Context, Result, bail, ensure};

use crate::{
    placement::Part,
    spatial::{Anchor, DIRECTIONS, Index},
};

pub struct Grounding {
    pub first: Anchor,
    pub end: Option<Anchor>,
    pub clearance: f64,
}

impl Grounding {
    pub fn bind(&self, part: &mut Part) {
        part.anchor.clone_from(&self.first.id);
        part.end_anchor = self.end.as_ref().map(|anchor| anchor.id.clone());
        part.clearance = self.clearance;
    }
}

fn terms(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub fn stage_brief<'a>(brief: &'a str, names: &[&str], stage: usize) -> &'a str {
    if names.len() < 2 {
        return brief;
    }
    let lower = brief.to_ascii_lowercase();
    let current = names[stage].to_ascii_lowercase();
    let Some(start) = lower.find(&current) else {
        return "";
    };
    let after_name = start + current.len();
    let end = names
        .iter()
        .skip(stage + 1)
        .filter_map(|name| {
            lower[after_name..]
                .find(&name.to_ascii_lowercase())
                .map(|i| i + after_name)
        })
        .min()
        .unwrap_or(brief.len());
    &brief[start..end]
}

fn has(words: &[String], term: &str) -> bool {
    words.iter().any(|word| word == term)
}

fn clearance(text: &str) -> f64 {
    let text = text.to_ascii_lowercase();
    let tokens = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    tokens
        .iter()
        .position(|word| matches!(*word, "gap" | "clearance"))
        .and_then(|index| {
            tokens[index + 1..]
                .iter()
                .copied()
                .find(|word| !matches!(*word, "of" | "to" | "at" | "is"))
        })
        .and_then(|word| word.trim_end_matches('.').parse().ok())
        .unwrap_or(0.0)
}

#[derive(Debug, PartialEq)]
enum Feature<'a> {
    Surface(&'a str),
    Center(&'a str),
    Sector(&'a str, &'static str),
    Crease(Option<usize>),
}

fn sector(words: &[String]) -> Option<(&str, &'static str)> {
    let side = |a, b| {
        if has(words, a) {
            Some(a)
        } else if has(words, b) {
            Some(b)
        } else {
            None
        }
    };
    let horizontal = side("right", "left");
    let lateral = side("front", "back");
    let height = side("top", "bottom");
    let tier = side("upper", "lower");
    if let (Some(h), Some(y), Some(x)) = (height, lateral, horizontal) {
        let suffix = match (y, x) {
            ("front", "right") => "front right",
            ("front", _) => "front left",
            ("back", "right") => "back right",
            _ => "back left",
        };
        return Some((h, suffix));
    }
    let tier = tier?;
    let face = words.iter().find_map(|word| match word.as_str() {
        "left" | "right" | "front" | "back" => Some(word.as_str()),
        _ => None,
    })?;
    let suffix = match (face, tier, lateral, horizontal) {
        ("left" | "right", "upper", Some("back"), _) => "back upper",
        ("left" | "right", "upper", Some("front"), _) => "front upper",
        ("left" | "right", "lower", Some("back"), _) => "back lower",
        ("left" | "right", "lower", Some("front"), _) => "front lower",
        ("front" | "back", "upper", _, Some("right")) => "right upper",
        ("front" | "back", "upper", _, Some("left")) => "left upper",
        ("front" | "back", "lower", _, Some("right")) => "right lower",
        ("front" | "back", "lower", _, Some("left")) => "left lower",
        _ => return None,
    };
    Some((face, suffix))
}

fn feature<'a>(before: &'a [String], after: &'a [String]) -> Result<Feature<'a>> {
    for context in [after, before] {
        if let Some(index) = context.iter().position(|word| word == "crease") {
            return Ok(Feature::Crease(
                context.get(index + 1).and_then(|word| word.parse().ok()),
            ));
        }
        if let Some((face, suffix)) = sector(context) {
            return Ok(Feature::Sector(face, suffix));
        }
    }
    ensure!(
        !has(before, "sector") && !has(after, "sector"),
        "Requested sector needs a face and two sector directions"
    );
    let face = after
        .iter()
        .chain(before.iter().rev())
        .find(|word| DIRECTIONS.iter().any(|(key, _)| word.as_str() == *key))
        .map_or("top", String::as_str);
    let center = before
        .iter()
        .chain(after)
        .any(|word| matches!(word.as_str(), "center" | "centered" | "centre" | "centred"));
    Ok(if center {
        Feature::Center(face)
    } else {
        Feature::Surface(face)
    })
}

fn resolve(index: &Index, object: usize, feature: Feature<'_>) -> Result<Anchor> {
    let name = &index.objects[object].name;
    let id = match feature {
        Feature::Sector(face, sector) => {
            return index
                .surface_sites(object)
                .into_iter()
                .find(|anchor| anchor.label == format!("{name} {face} {sector}"))
                .with_context(|| format!("No measured {face} {sector} sector on {name}"));
        }
        Feature::Crease(number) => {
            ensure!(
                number.is_some() || index.objects[object].creases == 1,
                "Name the exact crease on {name}. Found {} creases",
                index.objects[object].creases
            );
            return index
                .anchors
                .iter()
                .find(|a| {
                    a.object == Some(object)
                        && a.feature == "crease"
                        && number.is_none_or(|n| a.label == format!("{name} crease {n}"))
                })
                .cloned()
                .with_context(|| format!("Requested crease is unavailable on {name}"));
        }
        Feature::Center(face) => format!("o{object}-{face}-center"),
        Feature::Surface(face) => format!("o{object}-{face}"),
    };
    index
        .anchors
        .iter()
        .find(|a| a.id == id)
        .cloned()
        .with_context(|| format!("Requested anchor {id} is unavailable on {name}"))
}

fn parse(index: &Index, text: &str) -> Result<Option<Grounding>> {
    let words = terms(text);
    let is_span = words
        .iter()
        .any(|w| matches!(w.as_str(), "span" | "spans" | "spanning" | "endpoints"))
        || words.windows(2).any(|pair| pair == ["end", "anchor"])
        || (has(&words, "between") && (has(&words, "bridge") || has(&words, "connect")));
    let exact = is_span || has(&words, "crease") || has(&words, "sector");
    let mut matches = Vec::new();
    for (id, object) in index.objects.iter().enumerate() {
        let name = terms(&object.name);
        if !name.is_empty() {
            matches.extend(
                words
                    .windows(name.len())
                    .enumerate()
                    .filter(|(_, slice)| *slice == name)
                    .map(|(start, slice)| (start, start + slice.len(), id)),
            );
        }
    }
    matches.sort_by_key(|&(start, end, id)| (start, std::cmp::Reverse(end), id));
    let mut mentions = Vec::new();
    let mut last_end = 0;
    for entry @ (start, end, _) in matches {
        if start >= last_end {
            mentions.push(entry);
            last_end = end;
        }
    }
    if mentions.is_empty() {
        ensure!(
            !exact,
            "Requested feature or span requires a named object in the current Blender scene"
        );
        if has(&words, "origin") {
            return Ok(index
                .anchors
                .iter()
                .find(|a| a.id == "origin")
                .map(|a| Grounding {
                    first: a.clone(),
                    end: None,
                    clearance: clearance(text),
                }));
        }
        return Ok(None);
    }
    if exact && !is_span {
        let first = mentions[0].2;
        ensure!(
            mentions.iter().all(|mention| mention.2 == first),
            "Requested feature refers to more than one named mesh"
        );
    }
    let mut targets = Vec::new();
    for (i, &(start, end, id)) in mentions.iter().enumerate() {
        let prev = i.checked_sub(1).map_or(0, |p| mentions[p].1);
        let next = mentions.get(i + 1).map_or(words.len(), |m| m.0);
        let before = &words[prev.max(start.saturating_sub(10))..start];
        let after = &words[end..next.min(end + 6)];
        let description = feature(before, after)?;
        if targets
            .iter()
            .any(|(object, prior)| *object == id && *prior == description)
        {
            continue;
        }
        targets.push((id, description));
        if targets.len() == if is_span { 2 } else { 1 } {
            break;
        }
    }
    let (id, first) = targets.remove(0);
    ensure!(
        !has(&words, "sector") || is_span || matches!(first, Feature::Sector(..)),
        "The requested surface sector could not be identified"
    );
    ensure!(
        !has(&words, "crease") || is_span || matches!(first, Feature::Crease(..)),
        "The requested crease could not be identified"
    );
    let first = resolve(index, id, first)?;
    let end = if is_span {
        let (id, feature) = targets
            .pop()
            .context("Both named span anchors are required")?;
        let anchor = resolve(index, id, feature)?;
        if anchor.id == first.id {
            bail!("Span requires two distinct anchors");
        }
        Some(anchor)
    } else {
        None
    };
    Ok(Some(Grounding {
        first,
        end,
        clearance: clearance(text),
    }))
}

pub fn ground(index: &Index, original: &str, task: &str) -> Result<Option<Grounding>> {
    if let Some(grounding) = parse(index, original)? {
        return Ok(Some(grounding));
    }
    parse(index, task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        placement::{Shape, construct},
        spatial::{Mesh, Scene},
    };
    use glam::DVec3 as V;

    fn fixture() -> Index {
        let cube = |name: &str, x: f64| Mesh {
            name: name.into(),
            vertices: [
                V::ZERO,
                V::X,
                V::new(1., 1., 0.),
                V::Y,
                V::Z,
                V::new(1., 0., 1.),
                V::ONE,
                V::new(0., 1., 1.),
            ]
            .map(|p| p + V::X * x)
            .to_vec(),
            faces: vec![
                [0, 2, 1],
                [0, 3, 2],
                [4, 5, 6],
                [4, 6, 7],
                [0, 1, 5],
                [0, 5, 4],
                [1, 2, 6],
                [1, 6, 5],
                [2, 3, 7],
                [2, 7, 6],
                [3, 0, 4],
                [3, 4, 7],
            ],
            color: None,
            center_rays: Vec::new(),
        };
        let edge = Mesh {
            name: "Folded Sheet".into(),
            vertices: vec![V::ZERO, V::X, V::Y, V::Z],
            faces: vec![[0, 1, 2], [1, 0, 3]],
            color: None,
            center_rays: Vec::new(),
        };
        Index::new(&Scene {
            name: "Fixture".into(),
            digest: "test".into(),
            objects: vec![cube("Left Rail", 0.), cube("Right Rail", 3.), edge],
        })
        .unwrap()
    }

    #[test]
    fn keeps_sector_and_crease_specificity() {
        assert_eq!(
            feature(&terms("on the top front right surface sector of"), &[]).unwrap(),
            Feature::Sector("top", "front right")
        );
        assert_eq!(
            feature(&terms("closest to the shared sharp crease of"), &[]).unwrap(),
            Feature::Crease(None)
        );
        assert_eq!(
            feature(&[], &terms("left")).unwrap(),
            Feature::Surface("left")
        );
        assert_eq!(
            feature(&terms("at the top center of"), &[]).unwrap(),
            Feature::Center("top")
        );
    }

    #[test]
    fn isolates_each_original_stage() {
        let input = "Add Tilted Sentinel on Rotor Crown. Then add Sentinel Cap on Tilted Sentinel.";
        let names = ["Tilted Sentinel", "Sentinel Cap"];
        assert_eq!(
            stage_brief(input, &names, 0),
            "Tilted Sentinel on Rotor Crown. Then add "
        );
        assert_eq!(
            stage_brief(input, &names, 1),
            "Sentinel Cap on Tilted Sentinel."
        );
    }

    #[test]
    fn exact_sector_and_crease_cannot_be_replaced_with_face_anchors() -> Result<()> {
        let index = fixture();
        let sector = ground(
            &index,
            "Use the top front right sector of Left Rail",
            "Use the center of Left Rail",
        )?
        .unwrap();
        assert_eq!(sector.first.label, "Left Rail top front right");
        assert!(sector.first.point.distance(V::new(0.825, 0.175, 1.0)) < 1e-12);
        let crease = ground(
            &index,
            "Use the crease of Folded Sheet",
            "Use the back face",
        )?
        .unwrap();
        assert_eq!(crease.first.feature, "crease");
        assert!(crease.first.normal.distance((V::Y + V::Z).normalize()) < 1e-12);
        assert!(ground(&index, "Use the top sector of Left Rail", "Use the center").is_err());
        assert!(ground(&index, "Use the crease of Left Rail", "Use the top").is_err());
        Ok(())
    }

    #[test]
    fn span_uses_both_required_ends_and_derives_height() -> Result<()> {
        let index = fixture();
        let span = ground(
            &index,
            "Span from Left Rail right to Right Rail left, with clearance zero",
            "",
        )?
        .unwrap();
        let mut proposal = Part {
            name: "Crossbar".into(),
            shape: Shape::Cylinder,
            anchor: "origin".into(),
            width: 0.15,
            depth: Some(0.15),
            height: 0.0,
            clearance: 1.0,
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
        };
        span.bind(&mut proposal);
        let built = construct(&index, proposal, 1e-5, &[])?;
        assert_eq!(built.anchor.label, "Left Rail right");
        assert_eq!(built.end_anchor.unwrap().label, "Right Rail left");
        assert!((built.anchor.point.distance(built.end.unwrap()) - 2.).abs() < 1e-12);
        assert!(ground(&index, "Span from Left Rail right to Missing Rail left", "").is_err());
        assert_eq!(clearance("with a clearance of 0.025 units"), 0.025);
        Ok(())
    }
}
