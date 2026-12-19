use serde_json::{Value, json};

fn object(required: &[&str], properties: Value) -> Value {
    json!({"type":"object","additionalProperties":false,"required":required,"properties":properties})
}
fn list(items: Value, min: usize, max: usize) -> Value {
    json!({"type":"array","items":items,"minItems":min,"maxItems":max})
}
fn number() -> Value {
    json!({"type":"number"})
}
fn string() -> Value {
    json!({"type":"string"})
}
fn tag(value: &str) -> Value {
    json!({"const":value})
}
fn pair() -> Value {
    list(number(), 2, 2)
}
fn xyz() -> Value {
    list(number(), 3, 3)
}

pub fn plan(stage_limit: usize) -> Value {
    object(
        &["title", "visual_direction", "stages"],
        json!({
            "title":{"type":"string","maxLength":120},
            "visual_direction":{"type":"string","maxLength":480},
            "stages":list(stage(),1,stage_limit)
        }),
    )
}

pub fn art_direction() -> Value {
    let light = object(
        &["position", "target", "power", "size", "rgb"],
        json!({
            "position":xyz(),"target":xyz(),"power":number(),"size":number(),"rgb":xyz()
        }),
    );
    object(
        &["blueprint", "view", "lens", "margin", "lights", "connected"],
        json!({
            "blueprint":string(),"view":xyz(),"lens":number(),"margin":{"type":"number","minimum":1},"connected":{"type":"boolean"},
            "lights":{"type":"array","items":light,"minItems":1}
        }),
    )
}

pub fn art_review() -> Value {
    object(
        &["score", "accepted", "feedback", "lesson", "view"],
        json!({
            "score":{"type":"integer","minimum":0,"maximum":100},"accepted":{"type":"boolean"},
            "feedback":string(),"lesson":string(),"view":xyz()
        }),
    )
}

fn face() -> Value {
    json!({"enum":["top","bottom","left","right","front","back"]})
}

const PRIMITIVES: [&str; 5] = ["box", "cylinder", "cone", "sphere", "lathe"];
const CUSTOM: [&str; 6] = ["extrude", "inset", "loft", "sweep", "curve_sweep", "mesh"];

fn stage() -> Value {
    let support = object(
        &["object", "face"],
        json!({"object":string(),"face":face()}),
    );
    let optional = json!({"anyOf":[support,{"type":"null"}]});
    object(
        &["name", "task", "construction", "support"],
        json!({
            "name":string(),"task":string(),"construction":{"enum":PRIMITIVES.into_iter().chain(CUSTOM).collect::<Vec<_>>()},
            "support":optional,"end":optional
        }),
    )
}

fn custom(construction: &str) -> Option<Value> {
    let outline = list(pair(), 3, 128);
    let section = object(&["z", "outline"], json!({"z":number(),"outline":outline}));
    [
        object(&["kind","outline"],json!({"kind":tag("extrude"),"outline":outline})),
        object(&["kind","outline","margin"],json!({"kind":tag("inset"),"outline":outline,"margin":number()})),
        object(&["kind","sections"],json!({"kind":tag("loft"),"sections":list(section,2,96)})),
        object(&["kind","path","section"],json!({"kind":tag("sweep"),"path":list(xyz(),2,192),"section":outline})),
        object(&["kind","curves","steps","section"],json!({"kind":tag("curve_sweep"),
            "curves":list(list(xyz(),4,4),1,48),"steps":{"type":"integer","minimum":2,"maximum":64},"section":outline})),
        object(&["kind","vertices","faces"],json!({"kind":tag("mesh"),"vertices":list(xyz(),3,25000),
            "faces":list(list(json!({"type":"integer","minimum":0}),3,128),1,30000)}))
    ].into_iter().find(|schema| schema["properties"]["kind"]["const"] == construction)
}

fn finish_schema() -> Value {
    let texture = object(
        &["scale", "roughness_variation", "bump"],
        json!({"scale":number(),"roughness_variation":number(),"bump":number(),"secondary_color":string()}),
    );
    object(
        &["roughness", "metallic"],
        json!({
            "roughness":number(),"metallic":number(),"emission":number(),"transmission":number(),"coat":number(),
            "subsurface":number(),"ior":number(),"alpha":{"type":"number","minimum":0.05,"maximum":1.0},"texture":texture
        }),
    )
}

pub fn proposal(construction: &str, attached: bool, spanning: bool) -> Option<Value> {
    let finish = finish_schema();
    let profile = object(
        &["segments", "points"],
        json!({"segments":{"type":"integer","minimum":8,"maximum":96},"points":list(pair(),3,48)}),
    );
    let modifiers = list(
        json!({"oneOf":[
            object(&["kind","width","segments"],json!({"kind":tag("bevel"),"width":number(),"segments":{"type":"integer","minimum":1,"maximum":8}})),
            object(&["kind","levels","smooth"],json!({"kind":tag("subdivision"),"levels":{"type":"integer","minimum":1,"maximum":2},"smooth":{"type":"boolean"}})),
            object(&["kind","operation","operand"],json!({"kind":tag("boolean"),"operation":{"enum":["union","intersect","difference"]},"operand":string()}))
        ]}),
        1,
        5,
    );
    let repeat = object(
        &["count", "spacing"],
        json!({"count":{"type":"integer","minimum":2,"maximum":24},"spacing":pair()}),
    );
    let mut props = json!({
        "width":number(),"depth":number(),"height":number(),"color":string(),
        "yaw":number(),"pitch":number(),"roll":number(),"clearance":number(),
        "finish":{"$ref":"#/$defs/finish"},"modifiers":{"$ref":"#/$defs/modifiers"},"repeat":{"$ref":"#/$defs/repeat"}
    });
    let mut required = vec!["shape", "width", "depth", "height"];
    if CUSTOM.contains(&construction) {
        props["shape"] = tag("custom");
        props["custom"] = custom(construction)?;
        required.push("custom");
    } else {
        props["shape"] = tag(construction);
        match construction {
            "lathe" => {
                props["profile"] = profile;
                required.push("profile");
            }
            "sphere" => {
                props["segments"] = json!({"type":"integer","minimum":3,"maximum":128});
                props["rings"] = json!({"type":"integer","minimum":2,"maximum":96});
            }
            "cylinder" | "cone" => {
                props["segments"] = json!({"type":"integer","minimum":3,"maximum":128})
            }
            "box" => {}
            _ => return None,
        }
    }
    let part = object(&required, props);
    let position = |required| {
        if required {
            pair()
        } else {
            json!({"type":"null"})
        }
    };
    let required = if spanning {
        &["part", "uv", "end_uv"][..]
    } else {
        &["part", "uv"][..]
    };
    let mut schema = object(
        required,
        json!({"part":part,"uv":position(attached),"end_uv":position(spanning)}),
    );
    schema["$defs"] = json!({"finish":finish,"modifiers":modifiers,"repeat":repeat});
    Some(schema)
}

pub fn shot() -> Value {
    let camera = object(
        &["azimuth", "elevation", "fill", "lens"],
        json!({"azimuth":number(),"elevation":{"type":"number","minimum":-85,"maximum":85},
            "fill":{"type":"number","minimum":0.45,"maximum":0.95},"lens":{"type":"number","minimum":15,"maximum":120}}),
    );
    let light = object(
        &["azimuth", "elevation", "distance", "power", "size", "color"],
        json!({
            "azimuth":number(),"elevation":{"type":"number","minimum":-89,"maximum":89},
            "distance":{"type":"number","minimum":0.2,"maximum":12},"power":{"type":"number","minimum":0,"maximum":400},
            "size":{"type":"number","minimum":0.03,"maximum":40},"color":string()
        }),
    );
    object(
        &[
            "focus",
            "context",
            "camera",
            "lights",
            "sky",
            "horizon",
            "ambient_strength",
        ],
        json!({
            "focus":string(),"context":list(string(),0,12),"camera":camera,"lights":list(light,1,6),
            "sky":string(),"horizon":string(),"ambient_strength":{"type":"number","minimum":0,"maximum":5}
        }),
    )
}

pub fn review() -> Value {
    let material = object(
        &["object", "color", "finish"],
        json!({"object":string(),"color":string(),"finish":finish_schema()}),
    );
    let detail = stage();
    object(
        &["assessment", "revised_shot"],
        json!({"assessment":string(),"revised_shot":{"anyOf":[shot(),{"type":"null"}]},
            "materials":list(material,0,3),"detail":{"anyOf":[detail,{"type":"null"}]}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_schema_requires_samples_for_both_planned_faces() {
        let foundation = proposal("box", false, false).unwrap();
        assert_eq!(foundation["properties"]["uv"]["type"], "null");
        let span = proposal("sweep", true, true).unwrap();
        assert_eq!(span["properties"]["uv"]["type"], "array");
        assert_eq!(span["properties"]["end_uv"]["type"], "array");
        assert_eq!(span["required"], json!(["part", "uv", "end_uv"]));
        assert!(span["properties"].get("attach").is_none());
        let part = &span["properties"]["part"]["properties"];
        assert_eq!(part["shape"]["const"], "custom");
        assert_eq!(part["custom"]["properties"]["kind"]["const"], "sweep");
    }
}
