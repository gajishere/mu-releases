//! Pictures made by the models: finding the ones Codex and Antigravity made during a turn, and
//! `mu-ctl make_image`, which lets any other agent ask one of them for a picture.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::config::ProviderSettings;
use crate::media;

/// For all makers together; the agent that asked stops waiting at 660.
const LIMIT: Duration = Duration::from_secs(600);
/// Pictures count several times against a plan, so a runaway agent must not start many at once.
const AT_ONCE: usize = 3;
static RUNNING: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maker {
    Gpt,
    Gemini,
    Grok,
}

impl Maker {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gpt => "GPT",
            Self::Gemini => "Gemini",
            Self::Grok => "Grok",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub prompt: String,
    /// Pictures to change or to take the look from.
    pub from: Vec<PathBuf>,
    /// Tried in turn until one delivers.
    pub makers: Vec<Maker>,
}

pub fn order(params: &Value, working_dir: Option<&str>) -> Result<Order, String> {
    let prompt = params["prompt"].as_str().map(str::trim).filter(|p| !p.is_empty());
    let prompt = prompt.ok_or("Expected `{\"prompt\":\"what the picture shows\",\"files\":[\"optional reference.png\"],\"with\":\"gpt|gemini|grok\"}`")?;
    if prompt.chars().count() > 6000 {
        return Err("The prompt is too long (6000 characters at most)".into());
    }
    let from: Vec<PathBuf> = match params["files"].as_array() {
        Some(list) if !list.is_empty() => media::checked_files(params, working_dir)?.into_iter().map(PathBuf::from).collect(),
        _ => vec![],
    };
    if from.len() > 5 || from.iter().any(|f| media::kind_of(f) != Some(media::Kind::Picture)) {
        return Err("`files` takes up to 5 pictures".into());
    }
    let makers = match params["with"].as_str().map(|w| w.trim().to_lowercase()).as_deref() {
        None | Some("" | "auto") if crate::backend::grok::ready() => vec![Maker::Gpt, Maker::Gemini, Maker::Grok],
        None | Some("" | "auto") => vec![Maker::Gpt, Maker::Gemini],
        Some("grok" | "xai") => vec![Maker::Grok],
        Some("gpt" | "chatgpt" | "codex" | "openai") => vec![Maker::Gpt],
        Some("gemini" | "agy" | "antigravity" | "google") => vec![Maker::Gemini],
        Some(other) => return Err(format!("`with` must be gpt, gemini or grok, not {other}")),
    };
    Ok(Order { prompt: prompt.into(), from, makers })
}

/// Makes the picture. The error is written for the agent that asked.
pub async fn make(order: Order, providers: ProviderSettings) -> Result<(PathBuf, Maker), String> {
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let taken = RUNNING.fetch_add(1, Ordering::SeqCst);
    let _slot = Slot;
    if taken >= AT_ONCE {
        return Err(format!("{AT_ONCE} pictures are already being made; wait for one to finish"));
    }
    let mut errors = vec![];
    for maker in &order.makers {
        match make_with(*maker, &order, &providers, LIMIT / order.makers.len().max(2) as u32).await {
            Ok(file) => return Ok((file, *maker)),
            Err(e) => errors.push(format!("{}: {e}", maker.label())),
        }
    }
    Err(errors.join("; "))
}

async fn make_with(maker: Maker, order: &Order, providers: &ProviderSettings, limit: Duration) -> Result<PathBuf, String> {
    if maker == Maker::Grok {
        let (said, files) = crate::backend::grok::once(providers, "web_search,web_fetch,image_to_video,reference_to_video", &wording(order), limit).await?;
        return files.into_iter().next_back().map(PathBuf::from).ok_or_else(|| format!("no picture came back. It said: {}", said.chars().take(400).collect::<String>()));
    }
    // An empty folder: whoever draws has nothing to read or change around it.
    let room = std::env::temp_dir().join(format!("mu-picture-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&room).map_err(|e| e.to_string())?;
    let since = SystemTime::now();
    let ran = run(maker, order, providers, &room, limit).await;
    let _ = std::fs::remove_dir(&room);
    let said = ran?;
    let made = folder(maker, &said.conversation, false).map(|d| made_since(&d, since)).unwrap_or_default();
    made.into_iter().next_back().map(PathBuf::from).ok_or_else(|| {
        let why: String = said.text.trim().chars().take(400).collect();
        if why.is_empty() { "no picture came back".into() } else { format!("no picture came back. It said: {why}") }
    })
}

fn wording(order: &Order) -> String {
    let mut text = "Make exactly one picture with your image tool, from the request below. Do nothing else, then reply with: done.".to_string();
    if !order.from.is_empty() {
        text += "\nUse these pictures as references, or change them if the request says so (pass their paths to the image tool):";
        for f in &order.from {
            text += &format!("\n- {}", f.display());
        }
    }
    format!("{text}\n\nRequest:\n{}", order.prompt)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Said {
    conversation: String,
    text: String,
}

async fn run(maker: Maker, order: &Order, providers: &ProviderSettings, room: &Path, limit: Duration) -> Result<Said, String> {
    let (bin, mut args, stdin) = match maker {
        Maker::Gpt => {
            let mut args = vec!["exec".to_string()];
            args.extend(crate::chat::codex_exec_args());
            args.push("--json".into());
            args.extend(order.from.iter().flat_map(|f| ["-i".to_string(), f.to_string_lossy().into_owned()]));
            args.extend(["-c", "approval_policy=\"never\"", "-c", "model_reasoning_effort=\"low\"", "-"].map(String::from));
            (providers.codex_bin.trim(), args, Some(wording(order)))
        }
        Maker::Gemini => {
            let bin = providers.gemini_bin.trim();
            if !crate::backend::gemini::is_agy_binary(bin) {
                return Err("needs Antigravity (`agy`)".into());
            }
            let args = ["--sandbox", "--mode", "accept-edits", "--output-format", "stream-json"].map(String::from).to_vec();
            (bin, args, None)
        }
        Maker::Grok => return Err("runs by itself".into()),
    };
    if stdin.is_none() {
        for dir in order.from.iter().filter_map(|f| f.parent()) {
            args.extend(["--add-dir".to_string(), dir.to_string_lossy().into_owned()]);
        }
        args.extend(["--print".to_string(), wording(order)]);
    }
    let mut child = crate::backend::build_cli_command(bin)
        .args(args)
        .current_dir(room)
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't start `{bin}`: {e}"))?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(text.as_bytes()).await;
    }
    let mut errors = crate::backend::spawn_stderr_drain(child.stderr.take());
    let mut out = vec![];
    let mut pipe = child.stdout.take().ok_or("no output")?;
    if tokio::time::timeout(limit, pipe.read_to_end(&mut out)).await.is_err() {
        crate::backend::kill_process_tree(&mut child).await;
        return Err("gave no picture within 5 minutes".into());
    }
    let ended = child.wait().await;
    let mut said = read_output(&String::from_utf8_lossy(&out));
    if said.text.trim().is_empty() && !ended.is_ok_and(|s| s.success()) {
        said.text = errors.finish(Duration::from_millis(500)).await;
    }
    Ok(said)
}

/// The conversation a run belonged to, and its last words or error.
fn read_output(out: &str) -> Said {
    let mut said = Said::default();
    for v in out.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let at = |p: &str| v.pointer(p).and_then(Value::as_str);
        if let Some(id) = at("/thread_id").or_else(|| at("/conversation_id")).or_else(|| at("/result/conversation_id")) {
            said.conversation = id.into();
        }
        let message = (at("/item/type") == Some("agent_message")).then(|| at("/item/text")).flatten();
        if let Some(text) = message.or_else(|| at("/result/response")).or_else(|| at("/error/message")).or_else(|| at("/message")) {
            said.text = text.into();
        }
    }
    said
}

// ---------------------------------------------------------------- pictures of a turn

/// Where a maker leaves the pictures of one conversation.
fn folder(maker: Maker, conversation: &str, chat: bool) -> Option<PathBuf> {
    // The id becomes a path.
    if conversation.is_empty() || !conversation.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
    Some(match maker {
        Maker::Gpt => std::env::var_os("CODEX_HOME").map_or_else(|| home.join(".codex"), PathBuf::from).join("generated_images"),
        Maker::Gemini if chat => crate::config::MuConfig::config_dir().join("chat-antigravity/antigravity-cli/brain"),
        Maker::Gemini => home.join(".gemini/antigravity-cli/brain"),
        Maker::Grok => return None,
    }
    .join(conversation))
}

/// Oldest first.
fn made_since(dir: &Path, since: SystemTime) -> Vec<String> {
    let mut found: Vec<(SystemTime, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let at = e.metadata().ok()?.modified().ok()?;
            let path = e.path();
            // File times are coarser than the clock.
            (at + Duration::from_secs(2) >= since && media::check(&path) == Ok(media::Kind::Picture))
                .then(|| (at, path.to_string_lossy().into_owned()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|f| f.1).collect()
}

/// The conversation note showing what a turn drew, if it drew anything.
pub fn note_since(maker: Maker, conversation: &str, chat: bool, since: SystemTime) -> Option<String> {
    let mut files = made_since(&folder(maker, conversation, chat)?, since);
    files.truncate(12);
    (!files.is_empty()).then(|| media::note_text(&files, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn orders_are_checked() {
        let o = order(&json!({"prompt": " a cat "}), None).unwrap();
        assert_eq!((o.prompt.as_str(), o.makers.len()), ("a cat", 2));
        assert_eq!(order(&json!({"prompt": "x", "with": "Gemini"}), None).unwrap().makers, [Maker::Gemini]);
        assert!(order(&json!({"prompt": " "}), None).is_err());
        assert!(order(&json!({"prompt": "x", "with": "paint"}), None).is_err());
        assert!(order(&json!({"prompt": "x", "files": ["missing.png"]}), None).is_err());
    }

    #[test]
    fn output_of_both_programs_is_understood() {
        let codex = "{\"type\":\"thread.started\",\"thread_id\":\"t-1\"}\nnoise\n{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"done\"}}";
        assert_eq!(read_output(codex), Said { conversation: "t-1".into(), text: "done".into() });
        let failed = "{\"type\":\"thread.started\",\"thread_id\":\"t-2\"}\n{\"type\":\"turn.failed\",\"error\":{\"message\":\"usage limit\"}}";
        assert_eq!(read_output(failed).text, "usage limit");
        let agy = "{\"event\":\"result\",\"result\":{\"conversation_id\":\"c-1\",\"response\":\"C:/a.jpg\"}}";
        assert_eq!(read_output(agy).conversation, "c-1");
    }

    #[test]
    fn only_new_pictures_of_a_plain_conversation_id_count() {
        assert!(folder(Maker::Gpt, "../../secrets", false).is_none());
        assert!(folder(Maker::Gpt, "", false).is_none());
        let dir = std::env::temp_dir().join(format!("mu-pictures-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::new(2, 2).save(dir.join("a.png")).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        assert_eq!(made_since(&dir, SystemTime::now()).len(), 1);
        assert!(made_since(&dir, SystemTime::now() + Duration::from_secs(60)).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
