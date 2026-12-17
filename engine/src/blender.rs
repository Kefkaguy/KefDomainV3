use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

use crate::{placement::Construction, spatial::Scene};

pub enum Edit {
    Applied {
        name: String,
        deviation: f64,
        scene: Scene,
    },
    Stale(Scene),
}

#[derive(Clone)]
pub struct Blender(pub String);

impl Blender {
    async fn command(&self, payload: Value) -> Result<Value> {
        let literal = serde_json::to_string(&serde_json::to_string(&payload)?)?;
        let code = format!(
            "{}\nprint(json.dumps(export_scene(json.loads({literal})), separators=(',', ':'), allow_nan=False))",
            include_str!("../../blender/scene.py")
        );
        let data = serde_json::to_vec(&json!({"type":"execute_code","params":{"code":code}}))?;
        let mut socket = timeout(Duration::from_secs(2), TcpStream::connect(&self.0))
            .await
            .context("Blender MCP connection timed out")?
            .context("Blender MCP is offline. Start the server in Blender's MCP sidebar.")?;
        timeout(Duration::from_secs(50), async {
            socket.write_all(&data).await?;
            let mut buf = Vec::new();
            let mut chunk = vec![0; 64 * 1024];
            loop {
                let count = socket.read(&mut chunk).await?;
                ensure!(
                    count > 0,
                    "Blender MCP closed the connection before returning a result"
                );
                buf.extend_from_slice(&chunk[..count]);
                ensure!(
                    buf.len() <= 128 * 1024 * 1024,
                    "Blender snapshot exceeds the transport limit"
                );
                if buf
                    .iter()
                    .rev()
                    .find(|b| !b.is_ascii_whitespace())
                    .is_none_or(|&b| b != b'}')
                {
                    continue;
                }
                let reply = match serde_json::from_slice::<Value>(&buf) {
                    Ok(reply) => reply,
                    Err(err) if err.is_eof() => continue,
                    Err(err) => return Err(err.into()),
                };
                if reply["status"] == "error" {
                    bail!("Blender MCP: {}", reply["message"]);
                }
                let printed = reply["result"]["result"]
                    .as_str()
                    .or_else(|| reply["result"].as_str())
                    .context("Blender MCP returned an unexpected response")?;
                return serde_json::from_str(printed.trim())
                    .context("Blender did not return a scene capture");
            }
        })
        .await
        .context("Blender MCP timed out. The scene must be refreshed before another edit.")?
    }

    pub async fn snapshot(&self, known: Option<&str>) -> Result<Option<Scene>> {
        let mut reply = self
            .command(json!({"kind":"capture","known":known}))
            .await?;
        if reply["unchanged"] == true {
            return Ok(None);
        }
        Ok(Some(
            serde_json::from_value(reply["scene"].take()).context("Invalid scene capture")?,
        ))
    }

    pub async fn build(
        &self,
        expected: &str,
        part: &Construction,
        operation: &str,
    ) -> Result<Edit> {
        let mut reply = self
            .command(json!({
                "kind":"build","expected":expected,"geometry":part.geometry,
                "name":part.name,"color":part.color,"operation":operation,
                "precision":part.precision,"residual":part.residual,
            }))
            .await?;
        let scene =
            serde_json::from_value(reply["scene"].take()).context("Invalid post-edit capture")?;
        if reply["stale"] == true {
            return Ok(Edit::Stale(scene));
        }
        let name = reply["name"]
            .as_str()
            .context("Blender did not identify the created object")?
            .to_owned();
        let deviation = reply["deviation"]
            .as_f64()
            .context("Blender did not report precision")?;
        Ok(Edit::Applied {
            name,
            deviation,
            scene,
        })
    }
}
