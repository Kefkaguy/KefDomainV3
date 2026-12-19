use std::{
    fs::{self, File, OpenOptions},
    io::{BufWriter, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use glam::DVec3 as V;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    App, JobRequest, Stage,
    blender::Edit,
    placement::{Finish, Part, color, construct},
    spatial::{Anchor, Index},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    title: String,
    visual_direction: String,
    stages: Vec<StudioStage>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StudioStage {
    name: String,
    task: String,
    construction: String,
    support: Option<Support>,
    end: Option<Support>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Support {
    object: String,
    face: String,
}

impl StudioStage {
    fn display(&self) -> Stage {
        Stage {
            name: self.name.clone(),
            task: self.task.clone(),
        }
    }
}

impl Support {
    fn resolve(&self, index: &Index, uv: Option<[f64; 2]>) -> Result<Anchor> {
        let Self { object, face } = self;
        let uv = uv.with_context(|| format!("Choose a UV sample for {object} {face}"))?;
        let id = index
            .objects
            .iter()
            .position(|item| item.name.eq_ignore_ascii_case(object))
            .with_context(|| format!("No evaluated mesh named {object}"))?;
        index
            .relative_site(id, face, uv)
            .with_context(|| format!("Relative {face} sample does not intersect {object}"))
    }

    fn samples(&self, index: &Index) -> Value {
        const GRID: [f64; 5] = [0.0, -0.6, 0.6, -0.9, 0.9];
        let samples = GRID
            .into_iter()
            .flat_map(|u| GRID.into_iter().map(move |v| [u, v]))
            .filter_map(|uv| {
                self.resolve(index, Some(uv)).ok().map(|anchor| {
                json!({"uv":uv,"point":anchor.point.to_array().map(|x|(x*1e5).round()/1e5)})
            })
            })
            .take(10)
            .collect::<Vec<_>>();
        json!({"object":self.object,"face":self.face,"samples":samples})
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    part: Part,
    uv: Option<[f64; 2]>,
    end_uv: Option<[f64; 2]>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    azimuth: f64,
    elevation: f64,
    fill: f64,
    lens: f64,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Light {
    azimuth: f64,
    elevation: f64,
    distance: f64,
    power: f64,
    size: f64,
    color: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Shot {
    focus: String,
    context: Vec<String>,
    camera: Camera,
    lights: Vec<Light>,
    sky: String,
    horizon: String,
    ambient_strength: f64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    assessment: String,
    revised_shot: Option<Shot>,
    #[serde(default)]
    materials: Vec<MaterialRevision>,
    detail: Option<StudioStage>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MaterialRevision {
    object: String,
    color: String,
    finish: Finish,
}

impl Shot {
    fn transport(&self, index: &Index) -> Result<Value> {
        ensure!(
            index.objects.iter().any(|object| object.name == self.focus),
            "Camera focus is not an evaluated object"
        );
        ensure!(
            self.context.len() <= 12
                && self
                    .context
                    .iter()
                    .all(|name| index.objects.iter().any(|object| &object.name == name)),
            "Camera context names must identify actual scene objects"
        );
        ensure!(
            (0.45..=0.95).contains(&self.camera.fill)
                && (15.0..=120.0).contains(&self.camera.lens)
                && self.camera.azimuth.is_finite()
                && (-85.0..=85.0).contains(&self.camera.elevation),
            "Invalid camera parameters"
        );
        ensure!(
            (1..=6).contains(&self.lights.len()) && (0.0..=5.0).contains(&self.ambient_strength),
            "Invalid lighting budget"
        );
        let lights = self.lights.iter().map(|light| {
            ensure!(light.azimuth.is_finite() && (-89.0..=89.0).contains(&light.elevation)
                && (0.2..=12.0).contains(&light.distance) && (0.0..=400.0).contains(&light.power)
                && (0.03..=40.0).contains(&light.size),"Invalid light parameters");
            Ok(json!({"azimuth":light.azimuth,"elevation":light.elevation,"distance":light.distance,
                "power":light.power,"size":light.size,"color":color(&light.color)?}))
        }).collect::<Result<Vec<_>>>()?;
        let bounds = index
            .objects
            .iter()
            .filter(|object| object.name == self.focus || self.context.contains(&object.name))
            .map(|object| object.bounds)
            .collect::<Vec<_>>();
        let corners = bounds
            .iter()
            .flat_map(|bounds| {
                (0..8).map(move |i| {
                    V::from_array(std::array::from_fn(|axis| {
                        if i & (1 << axis) == 0 {
                            bounds.min[axis]
                        } else {
                            bounds.max[axis]
                        }
                    }))
                })
            })
            .collect::<Vec<_>>();
        let aim = corners.iter().copied().sum::<V>() / corners.len() as f64;
        let diameter = corners
            .iter()
            .flat_map(|a| corners.iter().map(move |b| a.distance(*b)))
            .fold(0.0, f64::max);
        ensure!(diameter > 0.0, "Shot focus has no measurable extent");
        let (sin_az, cos_az) = self.camera.azimuth.to_radians().sin_cos();
        let (sin_el, cos_el) = self.camera.elevation.to_radians().sin_cos();
        let backward = V::new(cos_az * cos_el, sin_az * cos_el, sin_el);
        let right = V::Z.cross(backward).normalize();
        let up = backward.cross(right);
        let sensor_width = 36.0;
        let near = (diameter * 1e-4).max(1e-5);
        let half_frame_x = (sensor_width / 2.0) * self.camera.fill / self.camera.lens;
        let half_frame_y = half_frame_x * f64::from(FINAL_SIZE[1]) / f64::from(FINAL_SIZE[0]);
        let distance = corners
            .iter()
            .map(|p| {
                let relative = *p - aim;
                relative.dot(backward)
                    + (relative.dot(right).abs() / half_frame_x)
                        .max(relative.dot(up).abs() / half_frame_y)
                        .max(near * 2.0)
            })
            .fold(near * 2.0, f64::max);
        Ok(
            json!({"focus":self.focus,"context":self.context,"aim":aim,"diameter":diameter,
            "camera":{"position":aim+backward*distance,"sensor_width":sensor_width,"lens":self.camera.lens,"near":near},
            "lights":lights,"sky":color(&self.sky)?,
            "horizon":color(&self.horizon)?,"ambient_strength":self.ambient_strength}),
        )
    }
}

const FINAL_SIZE: [u32; 2] = [1200, 750];

fn needs_exposure_revision(metrics: &Value) -> bool {
    metrics["subject_crop_dark_fraction"]
        .as_f64()
        .is_some_and(|fraction| fraction > 0.75)
}
const PREVIEW_SIZE: [u32; 2] = [640, 400];

struct BuildRun<'a> {
    archive: &'a mut Archive,
    model: &'a str,
    request: &'a JobRequest,
    visual_direction: &'a str,
    cancel: &'a mut tokio::sync::watch::Receiver<bool>,
    reports: &'a mut Vec<Value>,
    tries: &'a mut usize,
    limit: usize,
}

pub(crate) struct Archive {
    pub(crate) directory: PathBuf,
    trace: BufWriter<File>,
}

impl Archive {
    pub(crate) fn open() -> Result<Self> {
        let root = PathBuf::from(
            std::env::var_os("KEF_STUDIO_DIR").unwrap_or_else(|| ".runtime/studio".into()),
        );
        fs::create_dir_all(&root)?;
        let directory = std::path::absolute(root)?.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&directory)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join("trace.jsonl"))?;
        Ok(Self {
            directory,
            trace: BufWriter::new(file),
        })
    }
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }
    pub(crate) fn record(&mut self, value: Value) -> Result<()> {
        serde_json::to_writer(&mut self.trace, &value)?;
        self.trace.write_all(b"\n")?;
        self.trace.flush()?;
        Ok(())
    }
}

const PLAN: &str = r#"You are the sole art director and model-making agent for a Blender scene. Output JSON only with title, visual_direction, and stages. Each stage has a unique name, task, construction, support and optional end. Decide the story, focal silhouette, distinctive material palette, supporting shapes and scale rhythm from the artist's brief. Choose each construction method for the geometry that stage actually needs. Extrude makes constant depth silhouettes, inset adds stepped borders, loft transitions between contours, sweep and curve_sweep carry profiles through space, lathe can make open-rim vessels with an inner wall, mesh accepts freeform vertices and faces. Primitives suit shapes with simple profiles. Specify dimensions in consistent Blender units and state which surfaces or details should read in the final image. Build from supports to details. Use support {"object":"exact earlier stage name or measured mesh name","face":"top"} for every attached stage. Faces are top, bottom, front, back, left, or right. Use null for independent foundations. If the part must span two objects or faces, set end using the same object/face format. Face-local u,v will be chosen by the mesh author on measured geometry. The engine owns world XYZ. Respect the user brief and step budget."#;

const PART: &str = r##"You author one original mesh for the current stage. Return JSON with part, uv, and optional end_uv. Follow the plan's construction method and design the geometry, orientation and finish. The plan has already selected the support object and face. Choose uv, a pair of numbers from -1 to 1, to locate the part on that measured face. Consider existing meshes on the same support when choosing UV. The measured_surface_samples list provides working UV examples. If a UV misses, use a measured sample on the specified face. Use a null uv only for independent stages with null support. If the plan includes an end, choose end_uv on its specified face. Otherwise omit end_uv or set it null. Use measured dimensions to check scale relative to the other meshes.
part fields: shape (box,cylinder,sphere,cone,lathe,custom), width, depth, height, color (#RRGGBB), optional yaw,pitch,roll in degrees about the measured attachment frame. Optional segments (3 to 128 for cylinder,cone,sphere) and rings (2 to 96 for sphere). Optional finish with roughness, metallic (0 to 1), emission (0 to 50), transmission, coat, subsurface (0 to 1), ior (1 to 4), alpha (0 to 1), and texture {scale,roughness_variation,bump,secondary_color}. Preserve dimensions and use genuine artistic geometry where it contributes.
For lathe supply profile {"segments":20,"points":[[0,0],[0,1],[0.3,0.6],[0.7,0.9],[1,0.5],[1,0]]}; the [height,radius] polygon closes implicitly, covers height 0 to 1 and reaches radius 1. Hollow shapes return along an inside wall. Do not repeat the first point.
For custom supply exactly one custom variant: {"kind":"extrude","outline":[[0,0],[2,0],[2,1],[1,0.5],[0,1]]}; {"kind":"loft","sections":[{"z":0,"outline":[[0,0],[1,0],[0.5,1]]},{"z":1,"outline":[[0,0],[0.8,0],[0.4,0.8]]}]}; {"kind":"sweep","path":[[0,0,0],[0,0,1],[0.3,0,1.5]],"section":[[-1,-1],[1,-1],[1,1],[-1,1]]}; or {"kind":"mesh","vertices":[[0,0,0],[1,0,0],[0,1,0],[0,0,1]],"faces":[[0,2,1],[0,1,3],[1,2,3],[2,0,3]]}. All coordinates in custom data are local design space. The engine normalizes that shape to your specified dimensions and solves its world location. Outlines must be simple and loft sections use the same number and winding. Mesh faces are zero-indexed and edges must each belong to two oppositely wound faces. Use an explicit part extent and let measured surfaces determine all world coordinates. Return exactly one JSON object."##;

const SHOT: &str = r#"You are the cinematographer for the measured Blender scene. JSON only. Choose focus (exact main object) and context (other exact object names that belong in frame). The camera contains azimuth, elevation, lens in mm and fill, the requested fraction of the frame occupied by the specified objects, from 0.45 to 0.95. The engine computes the camera location to frame the selected geometry. Positive elevation looks down; azimuth zero looks from +X and -90 from -Y. Give 1 to 6 modeled area lights with azimuth, elevation, distance, power, size, and hex color. Light distances and sizes are relative to the framed assembly diameter; power is relative illuminance at the subject, so moving lights does not inadvertently underexpose it. Choose sky and horizon hex colors and the ambient strength. Maintain readable main forms, a deliberately chosen direction and separation, and a view that expresses the title and user brief."#;
const REVIEW: &str = r#"Evaluate the rendered preview against the original art brief. Distinguish observations from pixels and numeric measurements. Aim for a clear silhouette, intentional palette and visible form. Return assessment, plus revised_shot (a complete replacement or null), materials (up to three changes on exact object names created by this run, each with object, hex color and finish), and detail (one mesh stage or null) if a visible form needs a new measured detail. A detail has name, task, construction method and support {"object":"exact measured object name","face":"top, bottom, front, back, left, or right"}. Describe a useful custom shape without intersecting or hiding the subject. When judging exposure, consider focal-object luminance separately from dark negative space. Choose only design changes grounded in the evidence."#;

impl App {
    async fn studio_infer<T: DeserializeOwned>(
        &self,
        archive: &mut Archive,
        model: &str,
        system: &str,
        input: Value,
        budget: u32,
    ) -> Result<T> {
        use crate::studio_schema;
        let construction = input["stage"]["construction"].as_str().unwrap_or_default();
        let (name, schema) = match system {
            PLAN => ("scene_plan", studio_schema::plan()),
            PART => (
                "mesh_proposal",
                studio_schema::proposal(
                    construction,
                    !input["stage"]["support"].is_null(),
                    !input["stage"]["end"].is_null(),
                )
                .context("Unknown planned construction method")?,
            ),
            SHOT => ("shot", studio_schema::shot()),
            REVIEW => ("shot_review", studio_schema::review()),
            _ => bail!("Unknown studio request"),
        };
        let format =
            json!({"type":"json_schema","json_schema":{"name":name,"strict":true,"schema":schema}});
        let temperature = if input["prior_error"]
            .as_str()
            .is_some_and(|message| !message.is_empty())
        {
            0.60
        } else {
            0.32
        };
        let mut content = json!(input.to_string());
        let mut endpoint = self.model_url.as_str();
        let mut model = model.to_owned();
        if system == REVIEW {
            if let Some(reviewer) = &self.studio_review_url {
                endpoint = reviewer;
            }
            let models = self
                .http
                .get(format!("{endpoint}/models"))
                .timeout(std::time::Duration::from_secs(4))
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?;
            if self.studio_review_url.is_some() {
                model = models["data"][0]["id"]
                    .as_str()
                    .context("No model is loaded on the reviewer endpoint")?
                    .into();
            }
            let vision = models["data"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["id"] == model
                        && item["architecture"]["input_modalities"]
                            .as_array()
                            .is_some_and(|values| {
                                values.iter().any(|v| v == "image" || v == "vision")
                            })
                })
            });
            if vision {
                let data = tokio::fs::read(archive.path("preview.png")).await?;
                content = json!([{"type":"text","text":input.to_string()},
                    {"type":"image_url","image_url":{"url":format!("data:image/png;base64,{}",STANDARD.encode(data))}}]);
            }
            archive.record(json!({"kind":"review_input","model":model,"independent_endpoint":self.studio_review_url.is_some(),
                "preview_image_attached":vision}))?;
        }
        let request = json!({"model":model,"temperature":temperature,"max_tokens":budget,"response_format":format,
            "messages":[{"role":"system","content":system},{"role":"user","content":content}]});
        archive.record(json!({"kind":"model_request","request":request}))?;
        let response = self
            .http
            .post(format!("{endpoint}/chat/completions"))
            .json(&request)
            .send()
            .await
            .context("Studio could not connect to the local model")?;
        let status = response.status();
        let raw = response.text().await?;
        archive.record(json!({"kind":"model_response","http_status":status.as_u16(),"raw":raw}))?;
        ensure!(
            status.is_success(),
            "Studio model returned HTTP {status}: {}",
            raw.chars().take(280).collect::<String>()
        );
        let reply: Value = serde_json::from_str(&raw)?;
        let content: Value = serde_json::from_str(
            reply["choices"][0]["message"]["content"]
                .as_str()
                .context("Model returned no usable JSON")?,
        )
        .context("Model response is not JSON")?;
        if system == PART {
            let method = content["part"]["custom"]["kind"]
                .as_str()
                .or_else(|| content["part"]["shape"].as_str());
            ensure!(
                method == Some(construction),
                "Use the planned {construction} construction"
            );
        }
        serde_json::from_value(content).context("Model output did not match the studio schema")
    }

    pub(super) async fn run_studio(&self, request: JobRequest) -> Result<String> {
        let mut archive = Archive::open()?;
        self.event(
            "design",
            "Recording the model's studio run",
            json!({"directory":archive.directory}),
        );
        let model = self.discover().await?;
        let mut cancel = self.cancel.subscribe();
        let initial = {
            let _lock = self.exchange.lock().await;
            self.refresh().await?
        };
        self.phase("inference");
        let plan: Plan = tokio::select! {
            result=self.studio_infer(&mut archive,&model,PLAN,json!({"brief":request.prompt,"initial_objects":initial.index.objects,"step_limit":request.max_steps}),1500)=>result?,
            _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
        };
        ensure!(
            !plan.stages.is_empty()
                && plan.stages.len() <= request.max_steps
                && plan.stages.len() <= 24,
            "Model returned an invalid stage count"
        );
        let mut names = std::collections::HashSet::new();
        let mut available = initial
            .index
            .objects
            .iter()
            .map(|obj| obj.name.to_lowercase())
            .collect::<std::collections::HashSet<_>>();
        for stage in &plan.stages {
            let name = stage.name.trim().to_lowercase();
            ensure!(
                (1..=64).contains(&stage.name.trim().chars().count())
                    && (1..=900).contains(&stage.task.trim().chars().count())
                    && !available.contains(&name)
                    && names.insert(name.clone()),
                "Model returned invalid or duplicate stage names"
            );
            ensure!(
                stage
                    .support
                    .iter()
                    .chain(stage.end.iter())
                    .all(|support| available.contains(&support.object.to_lowercase())),
                "Stage {} must reference an existing mesh or earlier stage",
                stage.name
            );
            available.insert(name);
        }
        self.change(|state| {
            if let Some(job) = &mut state.job {
                job.stages = plan.stages.iter().map(StudioStage::display).collect()
            }
        });
        self.event("design", &plan.visual_direction, json!(plan));
        let mut reports = Vec::new();
        let mut tries = 0;
        {
            let mut build = BuildRun {
                archive: &mut archive,
                model: &model,
                request: &request,
                visual_direction: &plan.visual_direction,
                cancel: &mut cancel,
                reports: &mut reports,
                tries: &mut tries,
                limit: request.max_steps,
            };
            for stage in &plan.stages {
                self.studio_build_stage(stage, &mut build).await?;
            }
        }

        self.phase("inference");
        let world = {
            let _lock = self.exchange.lock().await;
            self.refresh().await?
        };
        let mut previous_error = None;
        let mut proposed = None;
        for _ in 0..3 {
            let candidate: Result<Shot> = tokio::select! {
                result=self.studio_infer(&mut archive,&model,SHOT,json!({"brief":request.prompt,"visual_direction":plan.visual_direction,"objects":world.index.objects,"prior_error":previous_error}),950)=>result,
                _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
            };
            match candidate.and_then(|shot| {
                shot.transport(&world.index)?;
                Ok(shot)
            }) {
                Ok(shot) => {
                    proposed = Some(shot);
                    break;
                }
                Err(error) => previous_error = Some(format!("{error:#}")),
            }
        }
        let mut shot = proposed.with_context(|| {
            previous_error.unwrap_or_else(|| "Studio did not receive a usable shot".into())
        })?;
        let preview = self
            .studio_render(&mut archive, &shot, "preview.png", false)
            .await?;
        self.phase("inference");
        let review: Result<Review> = tokio::select! {
            result=self.studio_infer(&mut archive,&model,REVIEW,json!({
                "brief":request.prompt,"visual_direction":plan.visual_direction,"shot":shot,"metrics":preview,
                "objects":world.index.objects,"generated_names":reports.iter().map(|v|&v["created"]).collect::<Vec<_>>()
            }),1050)=>result,
            _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
        };
        let mut assessment = None;
        match review {
            Ok(review) => {
                archive.record(json!({"kind":"render_review","assessment":review.assessment,"shot_proposed":review.revised_shot.is_some(),
                    "materials_proposed":review.materials.len(),"detail_proposed":review.detail.is_some()}))?;
                self.event("design", &review.assessment, preview);
                assessment = Some(review.assessment);
                if !review.materials.is_empty() {
                    ensure!(!*cancel.borrow(), "Run stopped");
                    if let Err(error) = self
                        .studio_restyle(&mut archive, &reports, &review.materials)
                        .await
                    {
                        archive.record(json!({"kind":"material_revision_rejected","reason":format!("{error:#}")}))?;
                        self.event(
                            "rejected",
                            "Material revision rejected",
                            json!({"error":format!("{error:#}")}),
                        );
                    }
                }
                if let Some(revised) = review.revised_shot {
                    match revised.transport(&world.index) {
                        Ok(_) => shot = revised,
                        Err(error) => archive.record(
                            json!({"kind":"shot_revision_rejected","reason":error.to_string()}),
                        )?,
                    }
                }
                if let Some(detail) = review.detail {
                    let valid = (1..=64).contains(&detail.name.trim().chars().count())
                        && (1..=900).contains(&detail.task.trim().chars().count())
                        && detail.support.is_some()
                        && tries < request.max_steps
                        && !names.contains(&detail.name.trim().to_lowercase());
                    if valid {
                        self.change(|state| {
                            if let Some(job) = &mut state.job {
                                job.stages.push(detail.display())
                            }
                        });
                        archive.record(json!({"kind":"detail_requested","stage":detail}))?;
                        let limit = request.max_steps.min(tries + 3);
                        let mut build = BuildRun {
                            archive: &mut archive,
                            model: &model,
                            request: &request,
                            visual_direction: &plan.visual_direction,
                            cancel: &mut cancel,
                            reports: &mut reports,
                            tries: &mut tries,
                            limit,
                        };
                        if let Err(error) = self.studio_build_stage(&detail, &mut build).await {
                            archive.record(
                                json!({"kind":"detail_rejected","reason":format!("{error:#}")}),
                            )?;
                            self.event(
                                "rejected",
                                "Render review detail could not be placed",
                                json!({"error":format!("{error:#}")}),
                            );
                        } else if shot.context.len() < 12 {
                            shot.context.push(detail.name.trim().to_owned());
                        }
                    } else {
                        archive.record(json!({"kind":"detail_rejected","reason":"Invalid or duplicate stage, or exhausted step budget"}))?;
                    }
                }
            }
            Err(error) => {
                self.event(
                    "rejected",
                    "Shot review unavailable",
                    json!({"error":format!("{error:#}")}),
                );
                archive
                    .record(json!({"kind":"shot_review_failed","reason":format!("{error:#}")}))?;
            }
        }
        ensure!(!*cancel.borrow(), "Run stopped");
        let revised_preview = self
            .studio_render(&mut archive, &shot, "revised-preview.png", false)
            .await?;
        if needs_exposure_revision(&revised_preview) {
            self.phase("inference");
            let current = {
                let _lock = self.exchange.lock().await;
                self.refresh().await?
            };
            let correction: Result<Shot> = tokio::select! {
                result=self.studio_infer(&mut archive,&model,SHOT,json!({
                    "brief":request.prompt,"visual_direction":plan.visual_direction,
                    "objects":current.index.objects,"current_shot":shot,"review":assessment,
                    "metrics":revised_preview,
                    "prior_error":"The focal crop is underexposed. Keep the same focus object. Revise the lighting and sightline so it is readable. Preserve deliberate dark negative space. Aim a key light at a visible side of the main form and adjust its relative power."
                }),950)=>result,
                _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
            };
            match correction {
                Ok(candidate) if candidate.transport(&current.index).is_ok() => {
                    let metrics = self
                        .studio_render(&mut archive, &candidate, "exposure-preview.png", false)
                        .await?;
                    let accepted = candidate.focus == shot.focus
                        && metrics["subject_crop_dark_fraction"].as_f64()
                            .zip(revised_preview["subject_crop_dark_fraction"].as_f64())
                            .is_some_and(|(after, before)| after < before)
                        && metrics["bright_fraction"].as_f64()
                            .is_some_and(|fraction| fraction < 0.10);
                    archive.record(json!({"kind":"exposure_revision","accepted":accepted}))?;
                    if accepted {
                        shot = candidate;
                    }
                }
                Ok(_) => archive.record(json!({"kind":"exposure_revision","accepted":false,"error":"Invalid shot"}))?,
                Err(error) => archive.record(json!({"kind":"exposure_revision","accepted":false,"error":format!("{error:#}")}))?,
            }
        }
        ensure!(!*cancel.borrow(), "Run stopped");
        self.studio_render(&mut archive, &shot, "scene.png", true)
            .await?;
        Ok(format!(
            "{} | {} verified parts | {}",
            plan.title,
            reports.len(),
            archive.directory.display()
        ))
    }

    async fn studio_build_stage(
        &self,
        stage: &StudioStage,
        build: &mut BuildRun<'_>,
    ) -> Result<()> {
        let request = build.request;
        let model = build.model;
        let visual_direction = build.visual_direction;
        let archive = &mut *build.archive;
        let cancel = &mut *build.cancel;
        let reports = &mut *build.reports;
        let tries = &mut *build.tries;
        let mut feedback = String::new();
        loop {
            ensure!(!*cancel.borrow(), "Run stopped");
            ensure!(
                *tries < build.limit,
                "Studio step budget exhausted with {} verified edits",
                reports.len()
            );
            *tries += 1;
            self.phase("sync");
            let world = {
                let _lock = self.exchange.lock().await;
                self.refresh().await?
            };
            ensure!(
                !world
                    .scene
                    .objects
                    .iter()
                    .any(|object| object.name.eq_ignore_ascii_case(&stage.name)),
                "{} already exists",
                stage.name
            );
            let surface_samples = stage
                .support
                .iter()
                .chain(stage.end.iter())
                .map(|support| support.samples(&world.index))
                .collect::<Vec<_>>();
            let input = json!({"brief":request.prompt,"visual_direction":visual_direction,"stage":stage,
                    "objects":world.index.objects,"measured_surface_samples":surface_samples,
                    "revision":world.revision,"prior_error":feedback});
            self.phase("inference");
            self.change(|state| {
                if let Some(job) = &mut state.job {
                    job.steps = *tries;
                }
            });
            let proposal: Result<Proposal> = tokio::select! {
                result=self.studio_infer(archive,model,PART,input,1200)=>result,
                _=cancel.wait_for(|stopped|*stopped)=>bail!("Run stopped"),
                _=self.scene_changed(world.revision)=>{feedback="Blender changed; design from the current measurement".into();continue;}
            };
            self.phase("solve");
            let prepared = proposal.and_then(|mut p| {
                ensure!(
                    stage.support.is_some() == p.uv.is_some()
                        && stage.end.is_some() == p.end_uv.is_some(),
                    "Choose one UV sample on each planned support face"
                );
                let start = if let Some(support) = &stage.support {
                    support.resolve(&world.index, p.uv)?
                } else {
                    world
                        .index
                        .anchors
                        .iter()
                        .find(|a| a.id == "origin")
                        .cloned()
                        .context("Scene origin is unavailable")?
                };
                let mut sites = vec![start];
                p.part.anchor = sites[0].id.clone();
                p.part.end_anchor = None;
                if let Some(end) = &stage.end {
                    let end = end.resolve(&world.index, p.end_uv)?;
                    p.part.end_anchor = Some(end.id.clone());
                    sites.push(end);
                }
                p.part.name = stage.name.trim().into();
                construct(&world.index, p.part, request.precision, &sites)
            });
            let part = match prepared {
                Ok(part) => part,
                Err(error) => {
                    feedback = format!("{error:#}");
                    self.event(
                        "rejected",
                        format!("{}: {feedback}", stage.name),
                        json!({"revision":world.revision}),
                    );
                    archive
                        .record(json!({"kind":"rejected","stage":stage.name,"reason":feedback}))?;
                    continue;
                }
            };
            let geometry = archive.path(&format!("mesh-{:02}.json", reports.len() + 1));
            serde_json::to_writer(BufWriter::new(File::create(&geometry)?), &part)?;
            let _lock = self.exchange.lock().await;
            ensure!(!*cancel.borrow(), "Run stopped");
            self.phase("commit");
            let operation = uuid::Uuid::new_v4().to_string();
            archive.record(json!({"kind":"tool_call","tool":"Blender MCP build","operation":operation,"expected_scene":world.scene.digest,"geometry":geometry}))?;
            match self
                .blender
                .build(&world.scene.digest, &part, &operation)
                .await?
            {
                Edit::Stale(scene) => {
                    self.accept(scene).await?;
                    feedback = "The measured Blender scene changed before commit".into();
                    archive.record(json!({"kind":"stale","operation":operation}))?;
                }
                Edit::Applied {
                    name,
                    deviation,
                    scene,
                } => {
                    let current = self.accept(scene).await?;
                    let report = json!({"created":name,"operation":operation,"deviation":deviation,"revision":current.revision,
                            "planned_support":stage.support,"planned_end":stage.end,
                            "used":{"anchor":part.anchor,"end":part.end_anchor,"center":part.center,"depth":part.depth,"radius_bound":part.radius_bound,
                            "residual":part.residual,"precision":part.precision},"vertices":part.geometry.vertices.len(),"faces":part.geometry.faces.len()});
                    archive.record(json!({"kind":"verified","result":report}))?;
                    self.event(
                        "committed",
                        format!("Verified {name} in Blender"),
                        report.clone(),
                    );
                    reports.push(report);
                    self.change(|state| {
                        if let Some(job) = &mut state.job {
                            job.changes = reports.len();
                        }
                    });
                    break;
                }
            }
        }
        Ok(())
    }

    async fn studio_restyle(
        &self,
        archive: &mut Archive,
        reports: &[Value],
        materials: &[MaterialRevision],
    ) -> Result<()> {
        ensure!(
            materials.len() <= 3,
            "Review proposed too many material changes"
        );
        let mut names = std::collections::HashSet::new();
        let changes=materials.iter().map(|change| {
            ensure!(names.insert(&change.object), "Duplicate material target");
            let created=reports.iter().find(|r|r["created"]==change.object).context("Only meshes generated by this run can be restyled")?;
            change.finish.validate()?;
            Ok(json!({"name":change.object,"operation":created["operation"],"color":color(&change.color)?,"finish":change.finish}))
        }).collect::<Result<Vec<_>>>()?;
        let _lock = self.exchange.lock().await;
        let world = self.refresh().await?;
        let payload = json!({"kind":"restyle","expected":world.scene.digest,"changes":changes});
        archive.record(
            json!({"kind":"tool_call","tool":"Blender MCP restyle","parameters":payload}),
        )?;
        let response = self.blender.command(payload).await?;
        ensure!(
            response["stale"] != true,
            "Scene changed before the material revision"
        );
        let scene = serde_json::from_value(response["scene"].clone())?;
        let current = self.accept(scene).await?;
        archive.record(
            json!({"kind":"materials_verified","revision":current.revision,"names":names}),
        )?;
        self.event(
            "design",
            format!("Applied {} reviewed material changes", changes.len()),
            json!({"revision":current.revision}),
        );
        Ok(())
    }

    async fn studio_render(
        &self,
        archive: &mut Archive,
        shot: &Shot,
        image: &str,
        final_image: bool,
    ) -> Result<Value> {
        self.phase("render");
        let _lock = self.exchange.lock().await;
        let world = self.refresh().await?;
        let shot = shot.transport(&world.index)?;
        let [width, height] = if final_image {
            FINAL_SIZE
        } else {
            PREVIEW_SIZE
        };
        let payload = json!({"kind":"shot","expected":world.scene.digest,"shot":shot,"image":archive.path(image),
            "width":width,"height":height,
            "blend":final_image.then(||archive.path("scene.blend"))});
        archive
            .record(json!({"kind":"tool_call","tool":"Blender MCP render","parameters":payload}))?;
        let result = self.blender.command(payload).await?;
        if result["stale"] == true {
            bail!("Blender changed before render. Studio archive retains verified commits");
        }
        archive.record(
            json!({"kind":"render_metrics","image":archive.path(image),"metrics":result}),
        )?;
        Ok(result)
    }
}
