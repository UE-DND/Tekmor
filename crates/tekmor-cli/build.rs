fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/tekmor.ico");
        println!("cargo:rerun-if-changed=../../distribution/windows/tekmor-cli.manifest");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/tekmor.ico");
        res.set("ProductName", "Tekmor");
        res.set("FileDescription", "Tekmor STM32 CLI");
        res.set("CompanyName", "UE-DND");
        res.set_manifest_file("../../distribution/windows/tekmor-cli.manifest");
        if let Err(err) = res.compile() {
            #[expect(
                clippy::panic,
                reason = "build script must fail on Windows resource error"
            )]
            {
                panic!("failed to compile Windows CLI resources: {err}");
            }
        }
    }
}
