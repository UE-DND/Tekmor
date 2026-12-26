fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=../../assets/icons/ochetos.ico");
        println!("cargo:rerun-if-changed=../../distribution/windows/ochetos-cli.manifest");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/icons/ochetos.ico");
        res.set("ProductName", "Ochetos");
        res.set("FileDescription", "Ochetos STM32 CLI");
        res.set("CompanyName", "UE-DND");
        res.set_manifest_file("../../distribution/windows/ochetos-cli.manifest");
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
