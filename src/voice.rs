use anyhow::{Result, anyhow};

/// Listens to a single spoken utterance via Windows' built-in offline `System.Speech`
/// recognizer (zero API keys, zero external dependencies).
#[cfg(windows)]
pub fn listen_once_voice_prompt(timeout_secs: u64) -> Result<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps = format!(
        "Add-Type -AssemblyName System.Speech; \
         $rec = New-Object System.Speech.Recognition.SpeechRecognitionEngine; \
         $rec.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar)); \
         $rec.SetInputToDefaultAudioDevice(); \
         $rec.InitialSilenceTimeout = [TimeSpan]::FromSeconds({timeout_secs}); \
         $rec.BabbleTimeout = [TimeSpan]::FromSeconds(12); \
         $res = $rec.Recognize(); \
         $rec.Dispose(); \
         if ($res -and $res.Text) {{ Write-Output $res.Text }}"
    );

    let out = std::process::Command::new("powershell")
        .args(["-STA", "-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(anyhow!(
            "Voice recognition unavailable{}",
            if err.is_empty() {
                String::new()
            } else {
                format!(": {err}")
            }
        ));
    }

    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        return Err(anyhow!("No speech detected"));
    }
    Ok(text)
}

#[cfg(not(windows))]
pub fn listen_once_voice_prompt(_timeout_secs: u64) -> Result<String> {
    Err(anyhow!("Built-in voice dictation is currently Windows-only"))
}
