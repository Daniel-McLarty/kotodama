// SPDX-License-Identifier: MPL-2.0

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rustc-link-arg=-fapple-link-rtlib");
    }

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("../../assets/icon.ico");
        resource.set("ProductName", "Kotodama");
        resource.set(
            "FileDescription",
            "Japanese pronunciation and pitch-accent trainer",
        );
        resource.set("LegalCopyright", "Copyright (c) 2026 Daniel McLarty (MPL-2.0)");

        if let Err(err) = resource.compile() {
            eprintln!("Failed to compile Windows icon/version resources: {err}");
            std::process::exit(1);
        }
    }
}
