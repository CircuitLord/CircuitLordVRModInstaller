fn main() {
    // local test builds override the release version
    println!("cargo:rerun-if-env-changed=INSTALLER_VERSION");
    let version = std::env::var("INSTALLER_VERSION").unwrap_or_else(|_| std::env::var("CARGO_PKG_VERSION").unwrap());
    println!("cargo:rustc-env=INSTALLER_VERSION={version}");

    let config = slint_build::CompilerConfiguration::new()
        .embed_resources(slint_build::EmbedResourcesKind::EmbedFiles)
        // translations live in lang/<locale>/LC_MESSAGES/<crate>.po and are embedded at build time
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/main.slint", config).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        // windows shows these in the exe's properties and the setup reads the installed version from them
        let parts: Vec<u64> = version.split(['.', '-']).take(3).map(|part| part.parse().unwrap()).collect();
        let packed = parts[0] << 48 | parts[1] << 32 | parts[2] << 16;
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("assets/app.ico")
            .set("FileDescription", "CircuitLord's VR Mod Installer")
            .set("ProductName", "CircuitLord's VR Mod Installer")
            .set("FileVersion", &format!("{}.{}.{}.0", parts[0], parts[1], parts[2]))
            .set("ProductVersion", &version)
            .set_version_info(winresource::VersionInfo::FILEVERSION, packed)
            .set_version_info(winresource::VersionInfo::PRODUCTVERSION, packed);
        resource.compile().unwrap();
    }
}
