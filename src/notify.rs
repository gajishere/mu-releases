//! Lightweight Windows desktop toast notifications for background session completions and approval prompts.

/// Constant toast script: contains no user text. Title/body arrive via environment variables
/// and are XML-escaped inside PowerShell.
#[allow(dead_code)]
const TOAST_PS: &str = "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
     [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; \
     $t = [System.Security.SecurityElement]::Escape($env:MU_TOAST_TITLE); \
     $b = [System.Security.SecurityElement]::Escape($env:MU_TOAST_BODY); \
     $l = [System.Security.SecurityElement]::Escape($env:MU_TOAST_LINK); \
     $xml = '<toast activationType=\"protocol\" launch=\"' + $l + '\"><visual><binding template=\"ToastGeneric\"><text>' + $t + '</text><text>' + $b + '</text></binding></visual></toast>'; \
     $doc = New-Object Windows.Data.Xml.Dom.XmlDocument; $doc.LoadXml($xml); \
     $toast = New-Object Windows.UI.Notifications.ToastNotification $doc; \
     [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($env:MU_TOAST_APP).Show($toast)";

/// Maps whitespace control characters (`\n`, `\r`, `\t`) to a single space (runs collapse),
/// drops other control characters (NUL makes process spawn fail) and truncates by chars.
#[allow(dead_code)]
fn sanitize_toast_text(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    // True while the last emitted char is a space that came from (or abuts) control whitespace.
    let mut ctrl_space = false;
    for c in s.chars() {
        if count >= max_chars {
            break;
        }
        if matches!(c, '\n' | '\r' | '\t') {
            if !ctrl_space && !out.ends_with(' ') {
                out.push(' ');
                count += 1;
            }
            ctrl_space = true;
        } else if c.is_control() {
            continue;
        } else if c == ' ' && ctrl_space {
            continue;
        } else {
            ctrl_space = false;
            out.push(c);
            count += 1;
        }
    }
    out
}

/// Deletes pasted-clipboard PNGs in `%TEMP%/mu-attachments` older than 7 days. Call once at startup.
pub fn prune_old_attachments() {
    let dir = std::env::temp_dir().join("mu-attachments");
    let Some(cutoff) = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(7 * 24 * 3600))
    else {
        return;
    };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("clip-")
            && name.ends_with(".png")
            && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < cutoff)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Shown under mu's own name and icon; clicking it opens `session` in mu.
pub fn send_desktop_notification(title: &str, body: &str, session: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("powershell")
            .env("MU_TOAST_TITLE", sanitize_toast_text(title, 120))
            .env("MU_TOAST_BODY", sanitize_toast_text(body, 180))
            .env("MU_TOAST_LINK", crate::background::session_link(session))
            .env("MU_TOAST_APP", crate::background::toast_id())
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", TOAST_PS])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body, session);
    }
}

/// Instant (<0.01ms) Windows Win32 check for whether the clipboard currently holds an image
/// (CF_BITMAP, CF_DIB, CF_DIBV5, registered "PNG", or optionally CF_HDROP for Explorer-copied files).
pub fn clipboard_has_image_fast(include_file_drop: bool) -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn IsClipboardFormatAvailable(format: u32) -> i32;
            fn RegisterClipboardFormatA(lpsz_format: *const u8) -> u32;
        }
        const CF_BITMAP: u32 = 2;
        const CF_DIB: u32 = 8;
        const CF_HDROP: u32 = 15;
        const CF_DIBV5: u32 = 17;
        unsafe {
            if IsClipboardFormatAvailable(CF_BITMAP) != 0
                || IsClipboardFormatAvailable(CF_DIB) != 0
                || IsClipboardFormatAvailable(CF_DIBV5) != 0
            {
                return true;
            }
            let cf_png = RegisterClipboardFormatA(b"PNG\0".as_ptr());
            if cf_png != 0 && IsClipboardFormatAvailable(cf_png) != 0 {
                return true;
            }
            if include_file_drop && IsClipboardFormatAvailable(CF_HDROP) != 0 {
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        let _ = include_file_drop;
        false
    }
}

/// Reads an image from the Windows clipboard across ALL common formats:
/// - Raw "PNG" stream (Chrome, Edge, Discord, Figma, Electron "Copy image")
/// - GDI Bitmap / DIB (Win+Shift+S Snipping Tool, PrintScreen, Paint)
/// - FileDrop list (Windows Explorer Ctrl+C on .png/.jpg/.webp/.gif/.bmp files)
/// Saves the PNG/image to `%TEMP%/mu-attachments/` and returns `(saved_path, display_name, mime_type, base64_data)`.
pub fn read_clipboard_image() -> Option<(std::path::PathBuf, String, String, String)> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let attach_dir = std::env::temp_dir().join("mu-attachments");
        let _ = std::fs::create_dir_all(&attach_dir);
        let out_file = attach_dir.join(format!("clip-{}.png", uuid::Uuid::new_v4()));
        let out_str = sanitize_toast_text(&out_file.to_string_lossy(), 32_000);

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ps = format!(
            r#"Add-Type -AssemblyName System.Windows.Forms, System.Drawing;
$dest = $env:MU_DEST;
$saved = $false;
$origName = '';
try {{
  if ([System.Windows.Forms.Clipboard]::ContainsData('PNG')) {{
    $raw = [System.Windows.Forms.Clipboard]::GetData('PNG');
    if ($raw -is [System.IO.MemoryStream]) {{
      [System.IO.File]::WriteAllBytes($dest, $raw.ToArray());
      $saved = $true;
    }}
  }}
}} catch {{}}
if (-not $saved) {{
  try {{
    $img = [System.Windows.Forms.Clipboard]::GetImage();
    if ($null -ne $img) {{
      $img.Save($dest, [System.Drawing.Imaging.ImageFormat]::Png);
      $img.Dispose();
      $saved = $true;
    }}
  }} catch {{}}
}}
if (-not $saved) {{
  try {{
    if ([System.Windows.Forms.Clipboard]::ContainsFileDropList()) {{
      $files = [System.Windows.Forms.Clipboard]::GetFileDropList();
      foreach ($f in $files) {{
        $ext = [System.IO.Path]::GetExtension($f).ToLowerInvariant();
        if ($ext -in @('.png','.jpg','.jpeg','.webp','.gif','.bmp')) {{
          $origName = [System.IO.Path]::GetFileName($f);
          Write-Output ('FILE:' + $f);
          exit 0;
        }}
      }}
    }}
  }} catch {{}}
}}
if ($saved -and (Test-Path -LiteralPath $dest)) {{
  Write-Output ('PNG:' + $dest);
}}"#
        );
        let out = Command::new("powershell")
            .env("MU_DEST", &out_str)
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &ps])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if let Some(path_str) = stdout.strip_prefix("PNG:") {
            let p = std::path::PathBuf::from(path_str.trim());
            let bytes = std::fs::read(&p).ok()?;
            if bytes.len() < 16 {
                return None;
            }
            return Some((p, String::new(), "image/png".into(), encode_base64(&bytes)));
        }
        if let Some(path_str) = stdout.strip_prefix("FILE:") {
            let src = std::path::PathBuf::from(path_str.trim());
            let bytes = std::fs::read(&src).ok()?;
            if bytes.len() < 16 {
                return None;
            }
            let name = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("image.png")
                .to_string();
            let ext = src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            let mime = match ext.as_str() {
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "gif" => "image/gif",
                "bmp" => "image/bmp",
                _ => "image/png",
            };
            return Some((src, name, mime.into(), encode_base64(&bytes)));
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Converts a local `.bmp` file (e.g. from Windows CF_DIB clipboard paste) into a compact `.png`
/// so Anthropic/OpenAI/Google vision APIs and Pi RPC always receive standard `image/png`.
pub fn convert_bmp_file_to_png(bmp_path: &std::path::Path) -> Option<(std::path::PathBuf, String)> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};

        let png_path = bmp_path.with_extension("png");
        let src_s = sanitize_toast_text(&bmp_path.to_string_lossy(), 32_000);
        let dst_s = sanitize_toast_text(&png_path.to_string_lossy(), 32_000);
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ps = "Add-Type -AssemblyName System.Drawing; \
             $img = [System.Drawing.Image]::FromFile($env:MU_SRC); \
             $img.Save($env:MU_DST, [System.Drawing.Imaging.ImageFormat]::Png); \
             $img.Dispose();";
        let out = Command::new("powershell")
            .env("MU_SRC", &src_s)
            .env("MU_DST", &dst_s)
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .ok()?;
        if !out.success() {
            return None;
        }
        let bytes = std::fs::read(&png_path).ok()?;
        if bytes.len() < 16 {
            return None;
        }
        let _ = std::fs::remove_file(bmp_path);
        Some((png_path, encode_base64(&bytes)))
    }
    #[cfg(not(windows))]
    {
        let _ = bmp_path;
        None
    }
}

/// Pure-Rust standard Base64 encoder for attaching local image files to vision prompts.
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_script_has_no_user_text_placeholders() {
        assert!(!TOAST_PS.contains('{'));
        assert!(TOAST_PS.contains("MU_TOAST_TITLE"));
        assert!(TOAST_PS.contains("MU_TOAST_BODY"));
        assert!(TOAST_PS.contains("SecurityElement"));
    }

    #[test]
    fn sanitize_toast_text_strips_and_truncates() {
        assert_eq!(sanitize_toast_text("a\0b\r\nc\u{7}d", 100), "ab cd");
        assert_eq!(sanitize_toast_text("echo a\n  \tb\n\nc", 100), "echo a b c");
        assert_eq!(sanitize_toast_text("my  file", 100), "my  file");
        assert_eq!(sanitize_toast_text("a\nbcdef", 3), "a b");
        assert_eq!(sanitize_toast_text("éééé", 2), "éé");
        assert_eq!(sanitize_toast_text("\u{2019}x", 5), "\u{2019}x");
    }

    #[test]
    fn encodes_standard_base64() {
        assert_eq!(encode_base64(b"mu!"), "bXUh");
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
    }
}
