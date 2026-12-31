const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn main() {
    // With MSVC (the official release toolchain) tauri-build embeds the Common-Controls 6
    // manifest in the executable. The GNU toolchain's windres shim drops inline manifests,
    // so for GNU builds place an external manifest next to the executable instead.
    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            use tauri_build::{Attributes, WindowsAttributes};
            if let Ok(out) = std::env::var("OUT_DIR") {
                if let Some(profile_dir) = std::path::Path::new(&out).ancestors().nth(3) {
                    let _ =
                        std::fs::write(profile_dir.join("truecode-desktop.exe.manifest"), MANIFEST);
                }
            }
            println!("cargo:rerun-if-changed=build.rs");
            tauri_build::try_build(
                Attributes::new().windows_attributes(WindowsAttributes::new_without_app_manifest()),
            )
            .expect("failed to run tauri-build");
        } else {
            tauri_build::build();
        }
    }
    #[cfg(not(windows))]
    {
        tauri_build::build();
    }
}
