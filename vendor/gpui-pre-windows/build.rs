// Modified for mu: what changed is listed above `[patch.crates-io]` in the root Cargo.toml.
#![allow(clippy::disallowed_methods, reason = "build scripts are exempt")]

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(target_os = "windows")]
    shader_compilation::compile_shaders();
}

/// Compiles the shaders with the d3dcompiler_47.dll that is part of Windows, so no build needs fxc.exe from the
/// Windows SDK. It runs in every profile: whether the crate embeds the result (`debug_assertions` off) is not
/// something a build script can see reliably.
#[cfg(target_os = "windows")]
mod shader_compilation {
    use std::{
        ffi::{CString, OsStr, c_void},
        fs,
        os::windows::ffi::OsStrExt,
        path::{Path, PathBuf},
        process,
        ptr::{null, null_mut},
    };

    /// What fxc's /O3 sets.
    const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;
    /// Resolves `#include` next to the source file.
    const D3D_COMPILE_STANDARD_FILE_INCLUDE: *mut c_void = 1 as *mut c_void;

    #[link(name = "d3dcompiler_47", kind = "raw-dylib")]
    unsafe extern "system" {
        fn D3DCompileFromFile(
            file_name: *const u16,
            defines: *const c_void,
            include: *mut c_void,
            entry_point: *const i8,
            target: *const i8,
            flags1: u32,
            flags2: u32,
            code: *mut *mut c_void,
            error_messages: *mut *mut c_void,
        ) -> i32;
        fn D3DWriteBlobToFile(blob: *mut c_void, file_name: *const u16, overwrite: i32) -> i32;
    }

    pub fn compile_shaders() {
        let source_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("src");
        let shader_path = source_dir.join("shaders.hlsl");
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());

        println!("cargo:rerun-if-changed={}", shader_path.display());
        println!(
            "cargo:rerun-if-changed={}",
            source_dir.join("alpha_correction.hlsl").display()
        );

        // Define all modules
        let modules = [
            "quad",
            "opaque_quad",
            "shadow",
            "path_tile",
            "underline",
            "monochrome_sprite",
            "subpixel_sprite",
            "polychrome_sprite",
        ];

        let mut rust_binding = String::new();
        for module in modules {
            for (stage, target) in [("vertex", "vs_4_1"), ("fragment", "ps_4_1")] {
                let entry_point = format!("{module}_{stage}");
                let file_name = format!("{entry_point}.cso");
                if let Err(error) =
                    compile_shader(&shader_path, &entry_point, target, &out_dir.join(&file_name))
                {
                    let error = error.trim().replace('\n', " ");
                    println!("cargo::error=Shader compilation failed for {entry_point}: {error}");
                    process::exit(1);
                }
                rust_binding += &format!(
                    "const {}_BYTES: &[u8] = include_bytes!(\"{file_name}\");\n",
                    entry_point.to_uppercase()
                );
            }
        }
        fs::write(out_dir.join("shaders_bytes.rs"), rust_binding)
            .expect("Failed to write Rust binding file");
    }

    fn compile_shader(
        shader_path: &Path,
        entry_point: &str,
        target: &str,
        output_path: &Path,
    ) -> Result<(), String> {
        let source = wide(shader_path.as_os_str());
        let output = wide(output_path.as_os_str());
        let entry_point = CString::new(entry_point).unwrap();
        let target = CString::new(target).unwrap();
        let (mut code, mut errors) = (null_mut(), null_mut());
        // SAFETY: the strings are zero-terminated and outlive the calls, and the blobs are only handed back to
        // the compiler. They are never released: this process ends in a moment.
        unsafe {
            let result = D3DCompileFromFile(
                source.as_ptr(),
                null(),
                D3D_COMPILE_STANDARD_FILE_INCLUDE,
                entry_point.as_ptr(),
                target.as_ptr(),
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &mut code,
                &mut errors,
            );
            if result < 0 {
                let mut message = format!("{result:#010x}");
                if !errors.is_null() && D3DWriteBlobToFile(errors, output.as_ptr(), 1) >= 0 {
                    let text = fs::read(output_path).unwrap_or_default();
                    message += &format!(" {}", String::from_utf8_lossy(&text).trim_end_matches('\0'));
                }
                return Err(message);
            }
            let result = D3DWriteBlobToFile(code, output.as_ptr(), 1);
            if result < 0 {
                return Err(format!("{result:#010x} writing {}", output_path.display()));
            }
        }
        Ok(())
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain([0]).collect()
    }
}
