use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn build_native(out_dir: &Path, target: &str, msvc: bool) {
    for path in ["native", "vendor/lua/src", "vendor/rebirth_addr"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=REPOSER_CXX");
    let root = env::current_dir().expect("missing source directory");
    let native_objects = out_dir.join("native");
    fs::create_dir_all(&native_objects).expect("could not create the bridge build directory");
    let output = out_dir.join("rePoserBridge.dll");
    let lua = root.join("vendor/lua/src");
    let rebirth = root.join("vendor/rebirth_addr");
    let mut sources = [
        "Unreal.cpp",
        "LuaReflection.cpp",
        "Mapping.cpp",
        "NativeConsole.cpp",
        "Runtime.cpp",
    ]
    .map(|file| root.join("native").join(file))
    .to_vec();
    sources.push(rebirth.join("rebirth_addr.cpp"));
    let mut lua_sources = fs::read_dir(&lua)
        .expect("missing Lua source")
        .map(|entry| entry.expect("could not read Lua source").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "c"))
        .collect::<Vec<_>>();
    lua_sources.sort_unstable();
    sources.extend(lua_sources);

    let compiler = env::var_os("REPOSER_CXX");
    let mut command = if msvc {
        let mut command = compiler.map(Command::new).unwrap_or_else(|| {
            find_msvc_tools::find(target, "cl.exe").unwrap_or_else(|| Command::new("cl.exe"))
        });
        command
            .args([
                "/nologo",
                "/std:c++17",
                "/TP",
                "/utf-8",
                "/EHsc",
                "/O2",
                "/MT",
                "/LD",
            ])
            .arg("/I")
            .arg(&lua)
            .arg("/I")
            .arg(&rebirth)
            .args(&sources)
            .arg(format!("/Fe{}", output.display()))
            .args(["/link", "user32.lib"]);
        command
    } else {
        let mut command = Command::new(compiler.unwrap_or_else(|| "g++".into()));
        command
            .args(["-std=c++17", "-shared", "-static", "-O2", "-x", "c++", "-I"])
            .arg(&lua)
            .arg("-I")
            .arg(&rebirth)
            .args(&sources)
            .arg("-o")
            .arg(&output)
            .arg("-luser32");
        command
    };
    let status = command
        .current_dir(native_objects)
        .status()
        .expect("could not start the native bridge compiler");
    assert!(
        status.success(),
        "Could not build the native rePoser bridge: {status}"
    );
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
    let (mut compiler, resource) = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => {
            build_native(&out_dir, &target, true);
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
            build_native(&out_dir, &target, false);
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
