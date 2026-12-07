use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn embed_runtime(out_dir: &Path) {
    println!("cargo:rerun-if-env-changed=REPOSER_UE4SS_BUNDLE");
    let local = Path::new("reposer-ue4ss.zip");
    println!("cargo:rerun-if-changed={}", local.display());
    let source = env::var_os("REPOSER_UE4SS_BUNDLE")
        .map(PathBuf::from)
        .or_else(|| local.exists().then(|| local.to_owned()));
    let output = out_dir.join("reposer-ue4ss.zip");
    let Some(source) = source else {
        assert!(
            env::var("PROFILE").as_deref() != Ok("release"),
            "A release build requires UE4SS. Put reposer-ue4ss.zip in the repository root or set REPOSER_UE4SS_BUNDLE to its absolute path."
        );
        fs::write(output, []).expect("could not mark this build as unbundled");
        return;
    };

    println!("cargo:rerun-if-changed={}", source.display());
    let bytes = fs::read(&source).unwrap_or_else(|error| {
        panic!("Could not read UE4SS bundle {}: {error}", source.display())
    });
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes))
        .unwrap_or_else(|error| panic!("Invalid UE4SS bundle {}: {error}", source.display()));
    for required in [
        "UE4SS.dll",
        "UE4SS-settings.ini",
        "VTableLayout.ini",
        "Mods/shared/UEHelpers/UEHelpers.lua",
        "VC143/vcruntime140.dll",
        "VC143/msvcp140_atomic_wait.dll",
        "VC143/msvcp140_codecvt_ids.dll",
    ] {
        assert!(
            archive
                .by_name(required)
                .is_ok_and(|entry| entry.is_file() && entry.size() > 0),
            "UE4SS bundle {} is missing a non-empty {required}",
            source.display()
        );
    }
    fs::write(output, &bytes).expect("could not embed the UE4SS runtime ZIP");
}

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
    embed_runtime(&out_dir);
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
