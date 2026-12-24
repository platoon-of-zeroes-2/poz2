use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{PlayerObservation, PointId, SquadRole};

/// High-level strategic directive issued by an external AI model (local LLM / RL policy)
/// or heuristic commander, consumed by the fast Tier-1 tactical micro engine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommanderDirective {
    /// Short tactical intent label shown in debug HUD (e.g. "Secure North Fuel & Flank Mid VP").
    #[serde(default)]
    pub plan_summary: String,
    /// Aggression tuning in `[0.2, 1.0]`.
    #[serde(default = "default_aggression")]
    pub aggression: f32,
    /// Optional priority capture point ID to focus effort on.
    #[serde(default)]
    pub priority_point_id: Option<PointId>,
    /// Optional preferred next unit to build once resources allow.
    #[serde(default)]
    pub preferred_build: Option<SquadRole>,
}

fn default_aggression() -> f32 {
    0.85
}

impl Default for CommanderDirective {
    fn default() -> Self {
        Self {
            plan_summary: "Balanced combined-arms pressure".into(),
            aggression: 0.85,
            priority_point_id: None,
            preferred_build: None,
        }
    }
}

/// Non-blocking async bridge to any local OpenAI-compatible / Ollama HTTP endpoint.
///
/// Strictly sends ONLY the fog-of-war-filtered `PlayerObservation` — never hidden enemy data.
pub struct ModelCommanderBridge {
    host_port: String,
    path: String,
    model_name: String,
    latest: Arc<Mutex<CommanderDirective>>,
    in_flight: Arc<Mutex<bool>>,
    last_request_tick: u64,
    interval_ticks: u64,
}

impl ModelCommanderBridge {
    /// Create a bridge from an HTTP URL like `"http://127.0.0.1:11434/v1/chat/completions"` and model name.
    pub fn new(
        endpoint_url: &str,
        model_name: impl Into<String>,
        interval_secs: u64,
    ) -> Option<Self> {
        let stripped = endpoint_url.strip_prefix("http://")?;
        let (host_port, path) = match stripped.find('/') {
            Some(i) => (stripped[..i].to_string(), stripped[i..].to_string()),
            None => (stripped.to_string(), "/v1/chat/completions".to_string()),
        };
        Some(Self {
            host_port,
            path,
            model_name: model_name.into(),
            latest: Arc::new(Mutex::new(CommanderDirective {
                plan_summary: "Connecting to AI model commander...".into(),
                ..Default::default()
            })),
            in_flight: Arc::new(Mutex::new(false)),
            last_request_tick: 0,
            interval_ticks: (interval_secs.max(4)) * 8,
        })
    }

    pub fn current_directive(&self) -> CommanderDirective {
        self.latest.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Trigger a non-blocking strategic update on a background thread if due.
    pub fn maybe_request_update(&mut self, obs: &PlayerObservation) {
        if obs.tick.saturating_sub(self.last_request_tick) < self.interval_ticks
            && self.last_request_tick > 0
        {
            return;
        }
        let Ok(mut busy) = self.in_flight.lock() else {
            return;
        };
        if *busy {
            return;
        }
        *busy = true;
        drop(busy);
        self.last_request_tick = obs.tick;

        let host_port = self.host_port.clone();
        let path = self.path.clone();
        let model = self.model_name.clone();
        let latest = Arc::clone(&self.latest);
        let in_flight = Arc::clone(&self.in_flight);
        let sitrep = serde_json::to_string(obs).unwrap_or_default();

        thread::spawn(move || {
            if let Some(dir) = query_openai_compat(&host_port, &path, &model, &sitrep)
                && let Ok(mut guard) = latest.lock()
            {
                *guard = dir;
            }
            if let Ok(mut busy) = in_flight.lock() {
                *busy = false;
            }
        });
    }
}

fn query_openai_compat(
    host_port: &str,
    path: &str,
    model: &str,
    sitrep_json: &str,
) -> Option<CommanderDirective> {
    let prompt = format!(
        "You are an expert Company of Heroes 2 RTS commander (no cheats, fog of war active). \
         Given this JSON battlefield observation, respond ONLY with a single JSON object matching: \
         {{\"plan_summary\":\"short intent\",\"aggression\":0.2..1.0,\"priority_point_id\":number|null,\"preferred_build\":\"Pioneer\"|\"LineInfantry\"|\"MachineGun\"|\"LightTank\"|null}}.\n\
         Observation:\n{sitrep_json}"
    );
    let body = serde_json::json!({
        "model": model,
        "temperature": 0.2,
        "max_tokens": 160,
        "messages": [
            {"role": "system", "content": "Output valid JSON only with no markdown fences."},
            {"role": "user", "content": prompt}
        ]
    })
    .to_string();

    let mut stream = TcpStream::connect(host_port).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(12)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).ok()?;

    let mut resp = String::new();
    stream.read_to_string(&mut resp).ok()?;
    let (_, json_body) = resp.split_once("\r\n\r\n")?;
    let parsed: serde_json::Value = serde_json::from_str(json_body.trim()).ok()?;
    let content = parsed
        .pointer("/choices/0/message/content")
        .and_then(|v| v.as_str())?;

    // Extract JSON object even if the model wraps it in prose or code fences
    let start = content.find('{')?;
    let end = content.rfind('}')?;
    serde_json::from_str::<CommanderDirective>(&content[start..=end]).ok()
}
