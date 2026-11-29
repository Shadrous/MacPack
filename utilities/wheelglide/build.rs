use std::{env, path::PathBuf, process::Command};

fn main() {
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("menu.o");
    assert!(
        Command::new("xcrun")
            .args(["clang", "-fobjc-arc", "-Os", "-c", "src/menu.m", "-o"])
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg={}", object.display());
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=ApplicationServices");
    println!("cargo:rerun-if-changed=src/menu.m");
}
