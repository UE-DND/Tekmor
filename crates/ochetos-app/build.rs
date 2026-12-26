fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && let Ok(out_dir) = std::env::var("OUT_DIR")
    {
        let out_path = std::path::PathBuf::from(out_dir);
        let plist_path = out_path.join("Info.plist");
        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleAllowMixedLocalizations</key>
  <true/>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>Ochetos</string>
  <key>CFBundleIdentifier</key>
  <string>com.ochetos.Ochetos</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleLocalizations</key>
  <array>
    <string>en</string>
    <string>zh-Hans</string>
  </array>
  <key>CFBundleName</key>
  <string>Ochetos</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>15.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
"#;
        if let Err(err) = std::fs::write(&plist_path, plist) {
            #[expect(
                clippy::panic,
                reason = "build script must fail if macOS Info.plist cannot be written"
            )]
            {
                panic!("failed to write macOS Info.plist: {err}");
            }
        }
        println!(
            "cargo:rustc-link-arg-bin=ochetos-app=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            plist_path.display()
        );
        // `NSOpenPanel` runs in an XPC service that reads `.lproj` directories next to
        // the executable when running unbundled via `cargo run`.
        if let Some(target_dir) = out_path
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "build"))
            .and_then(|p| p.parent())
        {
            for lproj in ["en.lproj", "zh-Hans.lproj"] {
                let dir = target_dir.join(lproj);
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    println!(
                        "cargo:warning=failed to create {} for macOS panel localization: {err}",
                        dir.display()
                    );
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/ochetos.ico");
        // GPUI embeds manifest #1. The Windows installer applies Ochetos’s manifest after linking.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/ochetos.ico");
        if let Err(err) = res.compile() {
            #[expect(
                clippy::panic,
                reason = "build script must fail on Windows resource error"
            )]
            {
                panic!("failed to compile Windows resources: {err}");
            }
        }
    }
}
