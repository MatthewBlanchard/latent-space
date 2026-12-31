#[cfg(feature = "desktop")]
use std::env;
#[cfg(feature = "steam-client")]
use std::path::PathBuf;
fn main() {
    println!("cargo:rustc-check-cfg=cfg(steam_release)");
    println!("cargo:rerun-if-env-changed=LATENT_STEAM_SDK");
    #[cfg(feature = "steam-client")]
    if let Some(root) = env::var_os("LATENT_STEAM_SDK") {
        let sdk = PathBuf::from(root).canonicalize().unwrap();
        let lib = sdk.join("redistributable_bin/linux64/libsteam_api.so");
        println!("cargo:rustc-env=LATENT_STEAM_LIB={}", lib.display());
        println!("cargo:rustc-cfg=steam_release");
        println!("cargo:rerun-if-changed=viewer/steam.cpp");
        println!(
            "cargo:rerun-if-changed={}",
            sdk.join("public/steam").display()
        );
        cc::Build::new()
            .cpp(true)
            .file("viewer/steam.cpp")
            .include(sdk.join("public"))
            .compile("steam_api_loader");
    }
    #[cfg(feature = "desktop")]
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "linux" {
        println!("cargo:rerun-if-changed=viewer/desktop.c");
        let gtk = pkg_config::probe_library("webkit2gtk-4.1").unwrap();
        cc::Build::new()
            .file("viewer/desktop.c")
            .includes(gtk.include_paths)
            .compile("desktop");
    }
}
