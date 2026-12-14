fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/tekmor.ico");
        println!("cargo:rerun-if-changed=../../distribution/windows/tekmor.exe.manifest");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/tekmor.ico");
        res.set_manifest_file("../../distribution/windows/tekmor.exe.manifest");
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
