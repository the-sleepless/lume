use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const FOLDER: &str = "shaders";

fn main() {
    println!("cargo:rerun-if-changed={FOLDER}");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    for entry in fs::read_dir(FOLDER).expect("the shaders folder exists") {
        let source = entry.expect("the shaders folder is readable").path();
        if source
            .extension()
            .is_none_or(|extension| extension != "comp")
        {
            continue;
        }
        let name = source.file_stem().expect("a file has a name");
        let name = name.to_string_lossy();
        let text = fs::read_to_string(&source).expect("the shader is readable");
        compile(&source, &output.join(format!("{name}.spv")), &[]);
        if text.contains("match.glsl") {
            let portable = output.join(format!("{name}-portable.spv"));
            compile(&source, &portable, &["-DPORTABLE"]);
        }
    }
}

fn compile(source: &Path, output: &Path, options: &[&str]) {
    let status = Command::new("glslc")
        .args(["--target-env=vulkan1.1", "-O", "-Werror"])
        .args(options)
        .arg("-o")
        .arg(output)
        .arg(source)
        .status()
        .expect("glslc (package shaderc) compiles the shaders");
    assert!(status.success(), "glslc failed on {}", source.display());
}
