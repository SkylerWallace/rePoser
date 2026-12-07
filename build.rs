use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/rePoser.rc");
    println!("cargo:rerun-if-changed=assets/rePoser.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");

    let major = env!("CARGO_PKG_VERSION_MAJOR");
    let minor = env!("CARGO_PKG_VERSION_MINOR");
    let patch = env!("CARGO_PKG_VERSION_PATCH");
    let numeric_version = format!("REPOSER_VERSION={major},{minor},{patch},0");
    let version_string = concat!("REPOSER_VERSION_STRING=\"", env!("CARGO_PKG_VERSION"), "\"");

    let target = env::var("TARGET").unwrap();
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=REPOSER_UE4SS_BUNDLE");
    let bundle = out_dir.join("reposer-ue4ss.zip");
    if let Some(source) = env::var_os("REPOSER_UE4SS_BUNDLE") {
        let source = PathBuf::from(source);
        println!("cargo:rerun-if-changed={}", source.display());
        std::fs::copy(source, bundle).expect("could not embed the UE4SS runtime ZIP");
    } else {
        std::fs::write(bundle, []).expect("could not mark this build as unbundled");
    }
    println!("cargo:rerun-if-env-changed=REPOSER_OODLE_DLL");
    let decoder = out_dir.join("oo2core_9_win64.dll");
    if let Some(source) = env::var_os("REPOSER_OODLE_DLL") {
        let source = PathBuf::from(source);
        println!("cargo:rerun-if-changed={}", source.display());
        std::fs::copy(source, decoder).expect("could not embed the Oodle decoder");
    } else {
        std::fs::write(decoder, []).expect("could not mark this build as missing Oodle");
    }
    let (mut compiler, resource) = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => {
            // The full Iced layout can exceed the default main-thread stack.
            println!("cargo:rustc-link-arg-bin=rePoser=/STACK:8388608");
            let resource = out_dir.join("rePoser.res");
            let mut compiler =
                find_msvc_tools::find(&target, "rc.exe").unwrap_or_else(|| Command::new("rc.exe"));
            let mut output = std::ffi::OsString::from("/fo");
            output.push(&resource);
            compiler
                .args([
                    "/nologo",
                    "/I",
                    "assets",
                    "/d",
                    &numeric_version,
                    "/d",
                    version_string,
                ])
                .arg(output);
            (compiler, resource)
        }
        Ok("gnu") => {
            println!("cargo:rustc-link-arg-bin=rePoser=-Wl,--stack,8388608");
            let resource = out_dir.join("rePoser-icon.o");
            let mut compiler = Command::new(env::var_os("WINDRES").unwrap_or("windres".into()));
            compiler
                .args([
                    "-I",
                    "assets",
                    "-D",
                    &numeric_version,
                    "-D",
                    version_string,
                    "-O",
                    "coff",
                    "-o",
                ])
                .arg(&resource);
            (compiler, resource)
        }
        _ => return,
    };
    let status = compiler
        .arg("assets/rePoser.rc")
        .status()
        .expect("could not start the Windows resource compiler");
    assert!(
        status.success(),
        "Windows resource compiler failed: {status}"
    );
    println!("cargo:rustc-link-arg-bin=rePoser={}", resource.display());
}
