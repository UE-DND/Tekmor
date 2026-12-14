fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/tekmor.ico");
        // GPUI embeds manifest #1. The Windows installer applies Tekmor’s manifest after linking.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/tekmor.ico");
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
