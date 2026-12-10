//! What the daemon's HTTP API returns, and the two calls that fetch it. Read-only but for the clip star.
use serde::Deserialize;

/// The daemon writes null for what it does not know (a live session has no duration yet).
fn or_default<'de, D: serde::Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize, Clone)]
pub struct Marker {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Seconds into the footage: `tVideo` on a session, `t` on a clip.
    #[serde(alias = "tVideo", default, deserialize_with = "or_default")]
    pub t: f64,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub game_name: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub map: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub duration_seconds: f64,
    #[serde(default, deserialize_with = "or_default")]
    pub marker_count: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub clip_count: u32,
    #[serde(default, deserialize_with = "or_default")]
    pub live: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub ram: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub footage_gone: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub audio_tracks: Vec<String>,
}

impl Session {
    pub fn name(&self) -> &str {
        self.game_name.as_deref().or(self.profile.as_deref()).unwrap_or("Unknown")
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub profile: String,
    pub file: String,
    #[serde(default, deserialize_with = "or_default")]
    pub bytes: u64,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub duration_seconds: f64,
    #[serde(default)]
    pub recorded_at: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub audio_tracks: Vec<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub starred: bool,
    #[serde(default, deserialize_with = "or_default")]
    pub markers: Vec<Marker>,
}

impl Clip {
    pub fn key(&self) -> String {
        format!("{}/{}", self.profile, self.file)
    }
    /// `/api/clips/<profile>/<file>`, each part escaped: profile names have spaces and colons.
    pub fn path(&self) -> String {
        format!("/api/clips/{}/{}", escape(&self.profile), escape(&self.file))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetail {
    pub id: String,
    #[serde(default, deserialize_with = "or_default")]
    pub recorded_seconds: f64,
    #[serde(default, deserialize_with = "or_default")]
    pub markers: Vec<Marker>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default, deserialize_with = "or_default")]
    pub state: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub elapsed_seconds: Option<f64>,
}

#[derive(Deserialize)]
pub struct Starred {
    pub starred: bool,
}

pub fn escape(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for b in part.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

pub fn get_text(url: &str) -> Result<String, String> {
    ureq::get(url).call().map_err(|e| e.to_string())?.body_mut().read_to_string().map_err(|e| e.to_string())
}

pub fn get_bytes(url: &str) -> Result<Vec<u8>, String> {
    ureq::get(url).call().map_err(|e| e.to_string())?.body_mut().read_to_vec().map_err(|e| e.to_string())
}

pub fn post(url: &str) -> Result<String, String> {
    ureq::post(url).send_empty().map_err(|e| e.to_string())?.body_mut().read_to_string().map_err(|e| e.to_string())
}

pub fn parse<T: for<'de> Deserialize<'de>>(body: Result<String, String>) -> Result<T, String> {
    serde_json::from_str(&body?).map_err(|e| e.to_string())
}
