use crate::{App, Index, JobRequest, Scene, studio::Archive};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const REVISE: &str = r#"You are repairing an existing Blender script. The previous code ran. Keep its correct geometry and materials and fix the measured and visible defects. Return the complete corrected Python program only. No fences, prose or scene setup. Use the feedback as your priority. Existing helpers are available:
material(name, rgb, roughness=0.5, metallic=0)
solid(name, center, size, mat, bevel=0, rotation=(0,0,0), sides=0)
beam(name, a, b, width, depth, mat, bevel=0, sides=0)
Native bpy, bmesh, math, Vector, Matrix and spatial are available too. Camera and lights are handled automatically. Plan each joint in coordinates. X is left/right, Y is front/back, Z is height. Each support runs from a lower Z to the underside of the supported part. Use shared coordinate variables and loops so paired features cannot drift apart. A centered span of length L ends at center minus and plus L/2. Keep all dimensions in meters. Maintain the requested style and deliberate silhouette."#;
const DIRECTOR: &str = r#"Design a striking, physically credible original artwork for this brief. Specify a distinctive visual motif, materials, negative spaces, structural connections and small crafted details. Give the maker a concise construction blueprint with consistent Z-up measurements in METERS only, exact center heights, contact planes and endpoints, preserving real-world proportions. Include all load-bearing parts. Select a clear three-quarter view unless the brief calls for another. Specify aimed area lights with power in watts scaled to the subject. Return JSON with blueprint (string), view (nonzero XYZ vector from center toward camera), lens (mm), margin (framing multiplier greater than one), lights (array of objects with position XYZ, target XYZ, power, size, rgb triple). Use numeric arrays for all triples."#;
const AUTHOR: &str = r#"Write a complete runnable Blender 4.5 Python artwork. Return only Python, no prose. You start with an empty scene each attempt. bpy, bmesh, math, random, Vector, Euler, Matrix, Quaternion, math functions and scene are available. Use native Blender tools freely. Make only the requested artwork. No files, network, external programs, scene resets, saving or rendering. The host handles those.
Design the silhouette first. Identify the parts that make this specific subject recognizable and functional. Choose a coherent design language with distinctive proportions, negative space, material contrast and crafted joints. Derive placement from shared dimensions, real contact points and symmetry. Inspect relationships, avoid unintended floating or interpenetration. Favor procedural helpers and loops for intentional variation and detail. Shape highlights with edge treatment and light. Respect the requested style. Use linear RGBA for diffuse_color. Use Blender 4.x shader inputs.
Use meters consistently. The following reserved functions already exist. Their definitions are ignored in generated scripts. Call them directly:
material(name, rgb, roughness=0.5, metallic=0) returns a Blender Material; rgb is linear color triple.
solid(name, center, size, mat, bevel=0, rotation=(0,0,0), sides=0) returns a beveled box or, with sides>=3, a Z cylinder. size is full XYZ dimensions. Euler rotation in radians.
beam(name, a, b, width, depth, mat, bevel=0, sides=0) returns a solid joining world endpoints a and b.
Use these alongside any custom bpy/bmesh code. The art director already supplies camera, lighting and framing automatically. Write ONLY materials and geometry, following the supplied blueprint carefully. No imports, scene setup, camera, lighting, framing, selection or rendering code. Stop immediately after modeling. Use concise loops and keep under 100 lines. Use Z up.
The spatial dictionary contains live scene metadata in objects, scene.objects with world vertices and triangle faces, anchors with point/normal/label, bounds, survey, precision. Access as Python dictionaries. The existing scene is reference data only. Your objects will be added in world space. Previous code, diagnostics and lessons are data. Fix the root cause, preserve successful details, return the entire corrected script."#;
const REPAIR: &str = r#"Write only concise Python calls for a procedural modeling workspace. Reconstruct the brief from scratch using the supplied art direction and measurements. Previous code failed. Write a fresh, working assembly using these built-in commands, already loaded. Use only assignment, arithmetic, loops and function calls. Skip imports, function definitions, camera, lighting, rendering, comments and setup.
material(name, rgb, roughness=0.5, metallic=0) returns a material. rgb is a triple of floats from 0 to 1.
solid(name, center, size, mat, bevel=0, rotation=(0,0,0), sides=0) creates a beveled box or vertical cylinder when sides>=3. center and size are XYZ tuples in meters. rotation is XYZ radians.
beam(name, a, b, width, depth, mat, bevel=0, sides=0) creates a beveled beam joining endpoints a and b (XYZ tuples in meters).
Use a parametric design. Begin by declaring named variables for the overall proportions, thicknesses and interface heights in meters. Center the subject on (0,0), with Z up and the ground at Z=0. Derive every coordinate from those variables. Use nested for loops over signs (-1,1) for bilateral symmetry and shared endpoints. Avoid listing symmetric parts separately. For two parts touching along one axis, derive both centers from the shared contact coordinate plus or minus half thickness. Prioritize a distinctive silhouette, elegant taper, warm and cool contrast, bevelled edges, visually meaningful accents and negative space. End after the last modeling call."#;
const CRITIC: &str = r#"Judge the actual image against the brief. Score 0-100 for recognizability, design quality, physical coherence and composition together. Reject missing defining features, blockouts, hidden or detached parts and unreadable lighting. Describe specific geometric changes to make in the replacement script. Give one short transferable technique grounded in the observed result, without object names or numeric recipes. Return JSON with score (integer), accepted (boolean), feedback (string), lesson (string), view (a revised 3-number direction from subject toward camera for the next attempt). Use a three-quarter view with distinct nonzero horizontal components and modest elevation to show depth. Z is up, front is negative Y."#;

#[derive(Deserialize, Serialize)]
struct Review {
    score: u8,
    accepted: bool,
    feedback: String,
    lesson: String,
    #[serde(default)]
    view: Option<[f64; 3]>,
}

fn python(text: &str) -> &str {
    let text = text
        .rsplit_once("<|im_start|>assistant")
        .map_or(text, |(_, body)| body);
    let text = text.split_once("<|im_end|>").map_or(text, |(body, _)| body);
    let text = text
        .rsplit_once("</think>")
        .map_or(text, |(_, code)| code)
        .trim();
    if text.starts_with("```") {
        text.split_once('\n')
            .map(|(_, body)| body.split("```").next().unwrap_or_default().trim())
            .unwrap_or_default()
    } else if let Some((_, body)) = text.split_once("```python") {
        body.split("```").next().unwrap_or_default().trim()
    } else {
        text
    }
}

fn bounds_components(objects: &[crate::spatial::Object], precision: f64) -> usize {
    fn root(parent: &mut [usize], mut id: usize) -> usize {
        while parent[id] != id {
            parent[id] = parent[parent[id]];
            id = parent[id];
        }
        id
    }
    let mut bounds = objects
        .iter()
        .map(|object| object.bounds)
        .collect::<Vec<_>>();
    bounds.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    let mut parent = (0..bounds.len()).collect::<Vec<_>>();
    let mut count = bounds.len();
    for (i, a) in bounds.iter().enumerate() {
        for (j, b) in bounds.iter().enumerate().skip(i + 1) {
            if b.min.x > a.max.x + precision {
                break;
            }
            if (a.min - b.max)
                .max(b.min - a.max)
                .max(glam::DVec3::ZERO)
                .length()
                > precision
            {
                continue;
            }
            let left = root(&mut parent, i);
            let right = root(&mut parent, j);
            if left != right {
                parent[right] = left;
                count -= 1;
            }
        }
    }
    count
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn round_vec(v: glam::DVec3) -> [f64; 3] {
    [round4(v.x), round4(v.y), round4(v.z)]
}

fn candidate_rank(
    accepted: bool,
    components: usize,
    separated: usize,
    score: u8,
) -> (
    bool,
    bool,
    u8,
    std::cmp::Reverse<usize>,
    std::cmp::Reverse<usize>,
) {
    let usable_connected = components == 1 && score >= 45;
    let effective_score = if components == 1 {
        score
    } else {
        let penalty = u8::try_from(components.saturating_sub(1))
            .unwrap_or(u8::MAX)
            .saturating_mul(8)
            .min(30);
        score.saturating_sub(penalty)
    };
    (
        accepted,
        usable_connected,
        effective_score,
        std::cmp::Reverse(components),
        std::cmp::Reverse(separated),
    )
}

fn load_baseline(path: &Path) -> Result<(String, Value)> {
    let prior: Value = serde_json::from_reader(fs::File::open(path.join("measurements.json"))?)?;
    let gaps = json!(
        prior["separated_bounds"]
            .as_array()
            .map(|arr| arr.iter().take(12).collect::<Vec<_>>())
            .unwrap_or_default()
    );
    let code: String = fs::read_to_string(path.join("executed.py"))?
        .chars()
        .take(8500)
        .collect();
    Ok((code, gaps))
}

fn measure(scene: &Scene, precision: f64) -> Result<Value> {
    let index = Index::new(scene)?;
    let gaps = index
        .objects
        .iter()
        .take(64)
        .filter_map(|a| {
            let (distance, gap, other) = index
                .objects
                .iter()
                .filter(|b| !std::ptr::eq(a, *b))
                .map(|b| {
                    let gap = (a.bounds.min - b.bounds.max)
                        .max(b.bounds.min - a.bounds.max)
                        .max(glam::DVec3::ZERO);
                    (gap.length(), gap, b)
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))?;
            (distance > precision).then(|| {
                json!({
                    "object": a.name,
                    "nearest": other.name,
                    "minimum_gap": distance,
                    "gap_xyz": round_vec(gap),
                    "object_bounds": {"min": round_vec(a.bounds.min), "max": round_vec(a.bounds.max)},
                    "nearest_bounds": {"min": round_vec(other.bounds.min), "max": round_vec(other.bounds.max)},
                })
            })
        })
        .collect::<Vec<_>>();
    let refinement = index
        .anchors
        .iter()
        .map(|a| index.localize(a, precision))
        .collect::<Vec<_>>();
    Ok(
        json!({"objects":index.objects,"anchors":index.anchors,"bounds":index.bounds,
        "bounds_components":bounds_components(&index.objects,precision),
        "survey":index.survey,"refinement":refinement,"precision":precision,"separated_bounds":gaps}),
    )
}

async fn render(exe: &Path, folder: &Path, code: &str, precision: f64) -> Result<Value> {
    fs::write(folder.join("design.py"), code)?;
    let log = fs::File::create(folder.join("blender.log"))?;
    let mut command = Command::new(exe);
    command
        .args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "1",
            "--python",
        ])
        .arg(folder.parent().unwrap().join("worker.py"))
        .arg("--")
        .arg(folder)
        .current_dir(folder)
        .kill_on_drop(true)
        .stderr(log.try_clone()?)
        .stdout(log);
    let status = tokio::time::timeout(Duration::from_secs(150), command.status())
        .await
        .context("Blender exceeded the render timeout")??;
    if !status.success() {
        let error = fs::read_to_string(folder.join("error.txt"))
            .unwrap_or_else(|_| format!("Blender exited with {status}"));
        bail!(
            "{}",
            error
                .lines()
                .rev()
                .take(7)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        )
    }
    let scene: Scene = serde_json::from_reader(fs::File::open(folder.join("geometry.json"))?)?;
    let data = measure(&scene, precision)?;
    ensure!(
        !scene.objects.is_empty()
            && folder.join("scene.blend").is_file()
            && folder.join("preview.png").is_file(),
        "Missing render or geometry"
    );
    fs::write(folder.join("measurements.json"), serde_json::to_vec(&data)?)?;
    Ok(data)
}

impl App {
    async fn art_reply(
        &self,
        archive: &mut Archive,
        url: &str,
        model: &str,
        system: &str,
        input: Value,
    ) -> Result<String> {
        let reviewing = system == CRITIC || system == DIRECTOR;
        let messages = if system == DIRECTOR {
            json!([{"role":"system","content":format!("{system} Set connected=true for a unified physical assembly whose parts must touch. Set false for scenes with intentionally separated meshes. Use a positive elevation and diagonal view unless the user requests otherwise.")},{"role":"user","content":input}])
        } else if system == AUTHOR || system == REPAIR {
            let mut context = input;
            let brief = context["brief"].take();
            json!([{"role":"system","content":format!("{system}\nContext and feedback: {context}")},{"role":"user","content":brief}])
        } else {
            json!([{"role":"system","content":system},{"role":"user","content":input}])
        };
        let mut request = json!({"model":model,"messages":messages,
            "temperature":if system == CRITIC {0.15}else if system==AUTHOR{0.25}else{0.5},"max_tokens":if reviewing {1300}else{3200}});
        if reviewing {
            let schema = if system == DIRECTOR {
                crate::studio_schema::art_direction()
            } else {
                crate::studio_schema::art_review()
            };
            request["response_format"] = json!({"type":"json_schema","json_schema":{"name":"art","strict":true,"schema":schema}});
        }
        archive.record(json!({"kind":"request","request":request}))?;
        let response = self
            .http
            .post(format!("{url}/chat/completions"))
            .json(&request)
            .send()
            .await?;
        let raw = response.text().await?;
        archive.record(json!({"kind":"response","raw":raw}))?;
        let reply: Value = serde_json::from_str(&raw)?;
        if !reply["error"].is_null() {
            bail!("{}", reply["error"])
        }
        if reply["choices"][0]["finish_reason"] == "length" {
            bail!(
                "Output was truncated. Use the supplied helpers and loops to write a much shorter complete script."
            )
        }
        Ok(reply["choices"][0]["message"]["content"]
            .as_str()
            .context("Missing model reply")?
            .to_owned())
    }

    pub(super) async fn artist(
        &self,
        request: &JobRequest,
        scene: &Scene,
        live: bool,
    ) -> Result<String> {
        let mut cancel = self.cancel.subscribe();
        let (folder, review, mut archive) = tokio::select! {
            result=self.art_candidates(request,scene)=>result?,
            _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
        };
        if live {
            let _lock = self.exchange.lock().await;
            ensure!(!*cancel.borrow(), "Run stopped");
            self.phase("commit");
            let payload = json!({"kind":"append_art","operation":uuid::Uuid::new_v4().to_string(),
                "expected":scene.digest,"blend":folder.join("scene.blend"),
                "geometry":folder.join("geometry.json"),"precision":request.precision});
            archive.record(json!({"kind":"tool_call","parameters":payload}))?;
            let mut result = self.blender.command(payload).await?;
            ensure!(
                result["stale"] != true,
                "Scene changed. Reviewed draft saved at {}",
                folder.display()
            );
            self.accept(serde_json::from_value(result["scene"].take())?)
                .await?;
            archive.record(json!({"kind":"append_verified","deviation":result["deviation"],"precision":request.precision}))?;
            self.change(|s| {
                if let Some(job) = &mut s.job {
                    job.changes = 1
                }
            });
        }
        Ok(format!(
            "Reviewed artwork {}/100 | {}",
            review.score,
            folder.display()
        ))
    }

    async fn art_candidates(
        &self,
        request: &JobRequest,
        scene: &Scene,
    ) -> Result<(PathBuf, Review, Archive)> {
        let exe = PathBuf::from(
            std::env::var_os("KEF_BLENDER_EXE")
                .context("Set KEF_BLENDER_EXE to the Blender executable")?,
        )
        .canonicalize()?;
        let model = self.discover().await?;
        let url = self.studio_review_url.as_ref().unwrap_or(&self.model_url);
        let models = self
            .http
            .get(format!("{url}/models"))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await?;
        let reviewer = &models["data"][0];
        ensure!(
            reviewer["architecture"]["input_modalities"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == "image" || v == "vision")),
            "Native art needs a vision model. Set KEF_STUDIO_REVIEW_URL to its local /v1 address"
        );
        let reviewer = reviewer["id"].as_str().context("Missing vision model ID")?;
        let mut archive = Archive::open()?;
        self.event(
            "design",
            "Native Blender artwork",
            json!({"directory":archive.directory}),
        );
        println!("Art archive {}", archive.directory.display());
        let mut data = measure(scene, request.precision)?;
        let objects = data["objects"]
            .as_array()
            .unwrap()
            .iter()
            .take(12)
            .cloned()
            .collect::<Vec<_>>();
        data["scene"] = json!(scene);
        fs::write(
            archive.path("worker.py"),
            concat!(
                include_str!("../../blender/scene.py"),
                "\n",
                include_str!("../../blender/artist.py")
            ),
        )?;
        let memory = archive.directory.parent().unwrap().join("art-lessons.json");
        let mut lessons: Vec<String> = if memory.exists() {
            serde_json::from_reader(fs::File::open(&memory)?)?
        } else {
            vec![]
        };
        self.phase("inference");
        let direction = self
            .art_reply(
                &mut archive,
                url,
                reviewer,
                DIRECTOR,
                json!(
                    json!({
                        "brief":request.prompt,"existing":objects,"lessons":lessons
                    })
                    .to_string()
                ),
            )
            .await?;
        let direction: Value = serde_json::from_str(&direction)?;
        let blueprint = direction["blueprint"]
            .as_str()
            .context("Missing design blueprint")?;
        self.event("design", blueprint, json!({"model":reviewer}));
        data["direction"] = direction.clone();
        fs::write(archive.path("spatial.json"), serde_json::to_vec(&data)?)?;
        let mut best: Option<(PathBuf, Review, usize, usize)> = None;
        let mut previous = String::new();
        let mut feedback = String::new();
        let mut measured_gaps = Value::Null;
        for step in 1..=request.max_steps {
            self.change(|s| {
                if let Some(job) = &mut s.job {
                    job.steps = step;
                    job.phase = "inference";
                }
            });
            let folder = archive.path(&format!("attempt-{step}"));
            fs::create_dir(&folder)?;
            fs::write(
                folder.join("direction.json"),
                serde_json::to_vec(&data["direction"])?,
            )?;
            let (author_url, author_model) = if step == 1 {
                (&self.model_url, model.as_str())
            } else {
                (url, reviewer)
            };
            let restart = step > 1 && best.is_none();
            let instruction = if restart {
                REPAIR
            } else if best.is_some() {
                REVISE
            } else {
                AUTHOR
            };
            let input = if let Some((best_folder, _, _, _)) = &best {
                let meta = json!({
                    "brief": request.prompt,
                    "blueprint": blueprint,
                    "existing": objects,
                    "lessons": lessons,
                    "feedback": feedback,
                    "separated_bounds": measured_gaps,
                });
                let mut content = vec![json!({
                    "type": "text",
                    "text": format!(
                        "Brief and measurements (JSON):\n{meta}\n\nWorking baseline script (make targeted fixes and return the complete corrected Python):\n```python\n{previous}\n```"
                    ),
                })];
                if let Ok(png) = fs::read(best_folder.join("preview.png")) {
                    content.push(json!({
                        "type": "image_url",
                        "image_url": {"url": format!("data:image/png;base64,{}", STANDARD.encode(png))},
                    }));
                }
                json!(content)
            } else if restart {
                json!({"brief":request.prompt,"feedback":feedback,"existing":objects,"lessons":lessons,"separated_bounds":measured_gaps})
            } else {
                json!({"brief":request.prompt,"blueprint":blueprint,"existing":objects,"lessons":lessons,"feedback":feedback,"separated_bounds":measured_gaps})
            };
            let response = self
                .art_reply(&mut archive, author_url, author_model, instruction, input)
                .await;
            let raw = match response {
                Ok(raw) => raw,
                Err(err) if err.to_string().starts_with("Output was truncated") => {
                    if let Some((path, r, _, _)) = &best {
                        if let Ok((code, gaps)) = load_baseline(path) {
                            previous = code;
                            measured_gaps = gaps;
                        }
                        feedback = format!(
                            "Previous edit hit the output limit. Apply a smaller, targeted fix to the baseline script. {}",
                            r.feedback
                        );
                    } else {
                        previous.clear();
                        feedback = err.to_string();
                    }
                    archive.record(json!({"kind":"truncated","step":step}))?;
                    continue;
                }
                Err(err) => return Err(err),
            };
            let code = python(&raw);
            if code.is_empty() {
                feedback =
                    "No executable Python was returned. Produce a complete modeling script.".into();
                archive.record(json!({"kind":"empty_script","step":step}))?;
                continue;
            }
            self.phase("render");
            let rendered = render(&exe, &folder, code, request.precision).await;
            let measurements = match rendered {
                Ok(value) => value,
                Err(error) => {
                    let error_note = format!(
                        "Repair this error. Replace faulty helper reimplementations with direct calls to preloaded functions. {error:#}"
                    );
                    if let Some((path, r, _, _)) = &best {
                        if let Ok((code, gaps)) = load_baseline(path) {
                            previous = code;
                            measured_gaps = gaps;
                        }
                        feedback = format!(
                            "Previous edit failed in Blender; reverted to working baseline. Fix this error while preserving the baseline structure: {error_note} Prior review: {}",
                            r.feedback
                        );
                    } else {
                        feedback = error_note;
                    }
                    archive.record(json!({"kind":"error","step":step,"error":feedback}))?;
                    self.event("rejected", &feedback, json!({"step":step}));
                    continue;
                }
            };
            let png = fs::read(folder.join("preview.png"))?;
            measured_gaps = json!(
                measurements["separated_bounds"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .take(12)
                    .collect::<Vec<_>>()
            );
            let input = json!([{"type":"text","text":json!({"brief":request.prompt,"current_view":data["direction"]["view"],"extent":measurements["bounds"],"meshes":measurements["objects"].as_array().unwrap().len(),"separated_bounds":measured_gaps}).to_string()},
                {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{}",STANDARD.encode(png))}}]);
            self.phase("inference");
            let reply = self
                .art_reply(&mut archive, url, reviewer, CRITIC, input)
                .await?;
            let mut review: Review = serde_json::from_str(&reply)?;
            if direction["connected"] == true && measurements["bounds_components"] != 1 {
                review.accepted = false;
                review.feedback = format!(
                    "Measured detached parts violate the assembly plan. Recompute their endpoints from joint variables. {}",
                    review.feedback
                );
            }
            ensure!(review.score <= 100, "Invalid review score");
            archive.record(json!({"kind":"review","step":step,"review":review}))?;
            self.event(
                "design",
                &review.feedback,
                json!({"score":review.score,"step":step}),
            );
            feedback = review.feedback.clone();
            let accepted = review.accepted;
            if !accepted
                && let Some(view) = review.view.filter(|v| v.iter().any(|x| x.abs() > 1e-6))
            {
                data["direction"]["view"] = json!(view);
                fs::write(archive.path("spatial.json"), serde_json::to_vec(&data)?)?;
            }
            let components =
                usize::try_from(measurements["bounds_components"].as_u64().unwrap_or(0))
                    .unwrap_or(usize::MAX);
            let separated = measurements["separated_bounds"]
                .as_array()
                .map_or(0, Vec::len);
            let rank = candidate_rank(accepted, components, separated, review.score);
            if best
                .as_ref()
                .is_none_or(|(_, r, c, s)| rank > candidate_rank(r.accepted, *c, *s, r.score))
            {
                previous = fs::read_to_string(folder.join("executed.py"))
                    .unwrap_or_else(|_| code.to_owned())
                    .chars()
                    .take(8500)
                    .collect();
                best = Some((folder, review, components, separated));
            } else if let Some((path, r, _, _)) = &best {
                let (code, gaps) = load_baseline(path)?;
                previous = code;
                measured_gaps = gaps;
                feedback = format!(
                    "Improve this stronger draft. {} Avoid regression: {}",
                    r.feedback, feedback
                );
            }
            if accepted {
                break;
            }
        }
        let (folder, review, _, _) =
            best.with_context(|| format!("No renderable draft. {feedback}"))?;
        if !review.accepted {
            bail!(
                "Visual review requested further changes. Best draft at {}. {}",
                folder.display(),
                review.feedback
            );
        }
        if !review.lesson.trim().is_empty() {
            lessons.push(review.lesson.chars().take(300).collect());
            lessons.drain(..lessons.len().saturating_sub(6));
            let temporary = archive.path("lessons.tmp");
            fs::write(&temporary, serde_json::to_vec(&lessons)?)?;
            fs::rename(temporary, memory)?;
        }
        Ok((folder, review, archive))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_script_after_reasoning_and_fences() {
        assert_eq!(python("</think>\n```python\nx = 1\n```"), "x = 1");
        assert_eq!(python("x = 1"), "x = 1");
        assert_eq!(python("</think>"), "");
        assert_eq!(
            python("<|im_start|>user\nbrief<|im_end|>\n<|im_start|>assistant\nx = 1<|im_end|>"),
            "x = 1"
        );
        assert_eq!(python("Here is the fix:\n```python\nx = 1\n```"), "x = 1");
    }

    #[test]
    fn ranks_connected_drafts_above_detached_ones() {
        let detached_many = candidate_rank(false, 5, 4, 78);
        let detached_one = candidate_rank(false, 2, 1, 72);
        let crude_box = candidate_rank(false, 1, 0, 20);
        let connected = candidate_rank(false, 1, 0, 60);
        let accepted = candidate_rank(true, 1, 0, 55);
        assert!(detached_one > detached_many);
        assert!(detached_one > crude_box);
        assert!(connected > detached_one);
        assert!(accepted > connected);
    }

    #[test]
    fn reports_separated_meshes_and_respects_precision() -> Result<()> {
        let scene: Scene = serde_json::from_value(json!({
            "name":"test","digest":"","objects":[
                {"name":"a","vertices":[[0,0,0],[1,0,0],[0,1,0]],"faces":[[0,1,2]]},
                {"name":"b","vertices":[[0,0,0.01],[1,0,0.01],[0,1,0.01]],"faces":[[0,1,2]]}
            ]
        }))?;
        let measured = measure(&scene, 1e-5)?;
        assert_eq!(measured["separated_bounds"][0]["minimum_gap"], 0.01);
        assert_eq!(
            measured["separated_bounds"][0]["gap_xyz"],
            json!([0.0, 0.0, 0.01])
        );
        assert_eq!(measured["bounds_components"], 2);
        assert_eq!(measure(&scene, 0.02)?["bounds_components"], 1);
        assert_eq!(measure(&scene, 0.02)?["separated_bounds"], json!([]));
        Ok(())
    }
}
