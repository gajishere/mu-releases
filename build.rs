use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/mu.ico");
    println!("cargo:rerun-if-changed=assets/bots/neko.ico");
    println!("cargo:rerun-if-changed=build.rs");

    write_setup_payload();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    let src_ico = manifest_dir.join("assets").join("mu.ico");
    if !src_ico.exists() {
        println!("cargo:warning=assets/mu.ico not found; skipping Windows icon embedding");
        return;
    }

    // Copy .ico into OUT_DIR so resource compilers do not trip on spaces or relative paths
    let out_ico = out_dir.join("mu.ico");
    fs::copy(&src_ico, &out_ico).expect("failed to copy mu.ico to OUT_DIR");
    let neko = manifest_dir.join("assets").join("bots").join("neko.ico");
    fs::copy(&neko, out_dir.join("neko.ico")).expect("failed to copy neko.ico to OUT_DIR");

    // Each binary gets its own icon + VERSIONINFO resource.
    // mu.exe also carries the bots' (number 2), which `bots::apply` puts first in their copy.
    let mu = resource_script(1, "mu.ico", "mu", "mu.exe") + &resource_script(2, "neko.ico", "neko-bots", "neko-bots.exe");
    embed_resource(&out_dir, "mu", "mu", &mu);
    embed_resource(&out_dir, "mu-setup", "mu_setup", &resource_script(1, "mu.ico", "mu setup", "mu-setup.exe"));
}

/// Compresses the built `mu.exe` named by `MU_SETUP_PAYLOAD` into `OUT_DIR/payload.bin` for the
/// installer to embed. Without it the file is empty and the installer reports a payload-less build.
fn write_setup_payload() {
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    println!("cargo:rerun-if-env-changed=MU_SETUP_PAYLOAD");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("payload.bin");
    let mut packed = Vec::new();
    if let Some(path) = env::var_os("MU_SETUP_PAYLOAD").filter(|p| !p.is_empty()) {
        println!("cargo:rerun-if-changed={}", Path::new(&path).display());
        let raw = fs::read(&path).unwrap_or_else(|e| {
            panic!("MU_SETUP_PAYLOAD {} unreadable: {e}", Path::new(&path).display())
        });
        // 8-byte little-endian length prefix, then the raw deflate stream.
        packed.extend_from_slice(&(raw.len() as u64).to_le_bytes());
        let mut enc = DeflateEncoder::new(packed, Compression::best());
        enc.write_all(&raw).expect("deflate payload");
        packed = enc.finish().expect("finish deflate");
    }
    fs::write(out, packed).expect("failed to write payload.bin");
}

fn embed_resource(out_dir: &Path, bin: &str, stem: &str, script: &str) {
    let rc_name = format!("{stem}_icon.rc");
    fs::write(out_dir.join(&rc_name), script).expect("failed to write .rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let res_path = out_dir.join(format!("{stem}_icon.res"));
        if compile_with_msvc_rc(out_dir, &rc_name, &res_path) {
            println!("cargo:rustc-link-arg-bin={bin}={}", res_path.display());
            return;
        }
    }

    let obj_path = out_dir.join(format!("{stem}_icon.o"));
    if compile_with_windres(out_dir, &rc_name, &obj_path) {
        println!("cargo:rustc-link-arg-bin={bin}={}", obj_path.display());
        return;
    }

    println!(
        "cargo:warning=could not embed assets/mu.ico: neither Windows SDK rc.exe, llvm-rc, nor windres succeeded"
    );
}

/// Icon plus a VERSIONINFO block (shown in Explorer's Properties -> Details).
fn resource_script(id: u8, icon: &str, desc: &str, orig: &str) -> String {
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let mut parts = version
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u16>().unwrap_or(0));
    let (a, b, c) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    format!(
        r#"{id} ICON "{icon}"

{id} VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "gajishere"
      VALUE "FileDescription", "{desc}"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{desc}"
      VALUE "LegalCopyright", "Copyright (c) 2026 gajishere. MIT License."
      VALUE "OriginalFilename", "{orig}"
      VALUE "ProductName", "mu"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    )
}

fn compile_with_msvc_rc(out_dir: &Path, rc_name: &str, res_path: &Path) -> bool {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(explicit) = env::var("RC") {
        if !explicit.trim().is_empty() {
            candidates.push(PathBuf::from(explicit));
        }
    }
    candidates.push(PathBuf::from("rc.exe"));
    candidates.extend(find_windows_kit_rc_exes());
    candidates.push(PathBuf::from("llvm-rc"));

    for tool in candidates {
        let output = Command::new(&tool)
            .current_dir(out_dir)
            .arg("/fo")
            .arg(res_path)
            .arg(rc_name)
            .output();

        match output {
            Ok(out) if out.status.success() && res_path.exists() => return true,
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let detail = if !stderr.trim().is_empty() {
                    stderr.trim()
                } else {
                    stdout.trim()
                };
                println!(
                    "cargo:warning={} failed to compile {rc_name} (exit {}): {}",
                    tool.display(),
                    out.status,
                    detail
                );
            }
            Err(_) => continue,
        }
    }
    false
}

fn compile_with_windres(out_dir: &Path, rc_name: &str, obj_path: &Path) -> bool {
    for tool in ["windres", "llvm-windres"] {
        let output = Command::new(tool)
            .current_dir(out_dir)
            .args([rc_name, "-O", "coff", "-o"])
            .arg(obj_path)
            .output();

        match output {
            Ok(out) if out.status.success() && obj_path.exists() => return true,
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                println!(
                    "cargo:warning={tool} failed to compile {rc_name} (exit {}): {}",
                    out.status,
                    stderr.trim()
                );
            }
            Err(_) => continue,
        }
    }
    false
}

fn find_windows_kit_rc_exes() -> Vec<PathBuf> {
    let host_arches: &[&str] = if cfg!(target_arch = "aarch64") {
        &["arm64", "x64", "x86"]
    } else if cfg!(target_arch = "x86") {
        &["x86"]
    } else {
        &["x64", "x86"]
    };

    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(val) = env::var(var) {
            roots.push(PathBuf::from(val).join("Windows Kits").join("10").join("bin"));
        }
    }
    let fallback_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if !roots.iter().any(|p| p == &fallback_root) {
        roots.push(fallback_root);
    }

    let mut found: Vec<(Vec<u32>, usize, PathBuf)> = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            let version: Vec<u32> = name_str
                .split('.')
                .map(|part| part.parse::<u32>())
                .collect::<Result<Vec<_>, _>>()
                .unwrap_or_default();
            if version.is_empty() {
                continue;
            }
            for (arch_rank, arch) in host_arches.iter().enumerate() {
                let candidate = path.join(arch).join("rc.exe");
                if candidate.is_file() {
                    found.push((version.clone(), arch_rank, candidate));
                }
            }
        }
        // Older SDK layout: Windows Kits\10\bin\<arch>\rc.exe
        for (arch_rank, arch) in host_arches.iter().enumerate() {
            let candidate = root.join(arch).join("rc.exe");
            if candidate.is_file() {
                found.push((vec![0], arch_rank, candidate));
            }
        }
    }

    // Prefer newest SDK version, then preferred host arch
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.into_iter().map(|(_, _, p)| p).collect()
}
