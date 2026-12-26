//! Кладёт иконку внутрь exe, чтобы Проводник и панель задач показывали её.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
        || std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
    {
        println!("cargo:warning=Иконка встраивается только при сборке через MinGW");
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let (rc, obj) = (out.join("icon.rc"), out.join("icon.o"));
    std::fs::write(&rc, "1 ICON \"assets/icon.ico\"\n").unwrap();
    let status = Command::new("windres")
        .args(["-O", "coff", "-i"])
        .arg(&rc)
        .arg("-o")
        .arg(&obj)
        .status()
        .expect("не найден windres: добавь папку bin из w64devkit в PATH");
    assert!(status.success(), "windres не смог собрать иконку");
    println!("cargo:rustc-link-arg-bins={}", obj.display());
}
