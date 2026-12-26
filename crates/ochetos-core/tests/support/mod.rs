#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use ochetos_core::command_runner::CommandRunner;
use ochetos_core::cube_cli::CubeCLI;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

static MOCK_CUBE_EXE: OnceLock<PathBuf> = OnceLock::new();

const MOCK_CUBE_SOURCE: &str = r##"
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn minimal_arm_elf() -> Vec<u8> {
    let ehdr_size = 52u32;
    let phdr_size = 32u32;
    let payload_off = ehdr_size + phdr_size;
    let mut vectors = Vec::new();
    vectors.extend_from_slice(&0x2002_0000u32.to_le_bytes());
    vectors.extend_from_slice(&0x0800_0101u32.to_le_bytes());
    vectors.resize(64, 0);

    let mut out = vec![0u8; payload_off as usize + vectors.len()];
    out[0..4].copy_from_slice(b"\x7FELF");
    out[4] = 1; // ELFCLASS32
    out[5] = 1; // ELFDATA2LSB
    out[6] = 1; // EV_CURRENT
    out[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    out[18..20].copy_from_slice(&40u16.to_le_bytes()); // EM_ARM
    out[20..24].copy_from_slice(&1u32.to_le_bytes());
    out[24..28].copy_from_slice(&0x0800_0101u32.to_le_bytes());
    out[28..32].copy_from_slice(&ehdr_size.to_le_bytes());
    out[40..42].copy_from_slice(&(ehdr_size as u16).to_le_bytes());
    out[42..44].copy_from_slice(&(phdr_size as u16).to_le_bytes());
    out[44..46].copy_from_slice(&1u16.to_le_bytes());

    let p = ehdr_size as usize;
    out[p..p + 4].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    out[p + 4..p + 8].copy_from_slice(&payload_off.to_le_bytes());
    out[p + 8..p + 12].copy_from_slice(&0x0800_0000u32.to_le_bytes());
    out[p + 12..p + 16].copy_from_slice(&0x0800_0000u32.to_le_bytes());
    out[p + 16..p + 20].copy_from_slice(&(vectors.len() as u32).to_le_bytes());
    out[p + 20..p + 24].copy_from_slice(&(vectors.len() as u32).to_le_bytes());
    out[p + 24..p + 28].copy_from_slice(&5u32.to_le_bytes());
    out[payload_off as usize..].copy_from_slice(&vectors);
    out
}

fn host_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "x86_64-windows"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64-darwin"
    } else {
        "x86_64-darwin"
    }
}

fn scan_bundles(registry: &Path) -> Vec<(String, String, PathBuf)> {
    let mut items = Vec::new();
    let Ok(names) = fs::read_dir(registry) else { return items; };
    for name_entry in names.flatten() {
        let bdir = name_entry.path();
        if !bdir.is_dir() { continue; }
        let name = name_entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.starts_with("bundle-update-") { continue; }
        let Ok(vers) = fs::read_dir(&bdir) else { continue; };
        for ver_entry in vers.flatten() {
            let vdir = ver_entry.path();
            if vdir.is_dir() {
                let ver = ver_entry.file_name().to_string_lossy().into_owned();
                items.push((name.clone(), ver, vdir));
            }
        }
    }
    items
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn create_tool_dir(vdir: &Path, name: &str, broken_exe: bool) {
    let bin = vdir.join("bin");
    let _ = fs::create_dir_all(&bin);
    let exe = std::env::current_exe().unwrap();
    let suffix = std::env::consts::EXE_SUFFIX;
    let tool_names: &[&str] = match name {
        "cmake" => &["cmake"],
        "ninja" => &["ninja"],
        "gnu-tools-for-stm32" => &["arm-none-eabi-gcc", "arm-none-eabi-g++", "arm-none-eabi-size"],
        "programmer" => &["STM32_Programmer_CLI"],
        _ => &[],
    };
    for t in tool_names {
        let dst = bin.join(format!("{t}{suffix}"));
        if broken_exe {
            let _ = fs::write(&dst, b"not executable");
        } else {
            let _ = fs::copy(&exe, &dst);
        }
    }
}

fn write_file_api(build_dir: &Path, target: &str, registry: Option<&Path>) {
    let reply = build_dir.join(".cmake/api/v1/reply");
    fs::create_dir_all(&reply).unwrap();
    fs::write(build_dir.join("CMakeCache.txt"), b"CMAKE_BUILD_TYPE:STRING=Debug\n").unwrap();
    let elf_name = format!("{target}.elf");
    let gcc_path = registry
        .and_then(|reg| {
            scan_bundles(reg)
                .into_iter()
                .filter(|(n, _, _)| n == "gnu-tools-for-stm32")
                .max_by(|a, b| a.1.cmp(&b.1))
                .map(|(_, _, p)| p.join("bin").join(format!("arm-none-eabi-gcc{}", std::env::consts::EXE_SUFFIX)))
        })
        .unwrap_or_else(|| PathBuf::from("arm-none-eabi-gcc"));
    fs::write(
        reply.join("index-1.json"),
        r#"{"cmake":{"generator":{"name":"Ninja"}},"reply":{"codemodel-v2":{"jsonFile":"codemodel-v2-1.json"},"cmakeFiles-v1":{"jsonFile":"cmakeFiles-v1-1.json"},"toolchains-v1":{"jsonFile":"toolchains-v1-1.json"}}}"#,
    )
    .unwrap();
    fs::write(
        reply.join("cmakeFiles-v1-1.json"),
        r#"{"version":{"minor":1},"inputs":[{"path":"CMakeLists.txt","isGenerated":false}]}"#,
    )
    .unwrap();
    fs::write(
        reply.join("toolchains-v1-1.json"),
        format!(r#"{{"toolchains":[{{"compiler":{{"path":"{}"}}}}]}}"#, json_escape(&gcc_path.to_string_lossy())),
    )
    .unwrap();
    fs::write(
        reply.join("codemodel-v2-1.json"),
        format!(r#"{{"configurations":[{{"targets":[{{"name":"{target}","jsonFile":"target-{target}-1.json"}}]}}]}}"#),
    )
    .unwrap();
    fs::write(
        reply.join(format!("target-{target}-1.json")),
        format!(r#"{{"type":"EXECUTABLE","artifacts":[{{"path":"{elf_name}"}}]}}"#),
    )
    .unwrap();
}

fn main() {
    let invoked = std::env::args().next().unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if invoked.contains("arm-none-eabi-gcc")
        || invoked.contains("arm-none-eabi-size")
        || invoked.contains("cmake")
        || invoked.contains("ninja")
        || invoked.contains("STM32_Programmer_CLI")
    {
        if invoked.contains("arm-none-eabi-size") {
            println!("section              size         addr\n.isr_vector           256   0x08000000\n.text                1024   0x08000100\n.data                  32   0x20000000\n.bss                  128   0x20000020");
        } else {
            println!("mock tool 1.0.0");
        }
        return;
    }

    if args.first().map(String::as_str) == Some("--version") {
        println!("0.12.0");
        return;
    }

    let registry = std::env::var("CUBE_BUNDLE_PATH").map(PathBuf::from).ok();

    if let Some(pos) = args.iter().position(|a| a == "--resolve") {
        let Some(ref reg) = registry else { std::process::exit(2); };
        let cmd = args.get(pos + 1).map(String::as_str).unwrap_or("");
        let owner = match cmd {
            "cmake" => "cmake",
            "ninja" => "ninja",
            "arm-none-eabi-gcc" | "arm-none-eabi-size" => "gnu-tools-for-stm32",
            "programmer" | "STM32_Programmer_CLI" => "cubeprogrammer",
            _ => cmd,
        };
        let mut versions: BTreeMap<String, PathBuf> = BTreeMap::new();
        for (n, v, p) in scan_bundles(reg) {
            if n == owner {
                versions.insert(v, p);
            }
        }
        if let Some((ver, p)) = versions.into_iter().next_back() {
            let exe_name = if cmd == "programmer" { "STM32_Programmer_CLI" } else { cmd };
            let exe_path = p.join("bin").join(format!("{exe_name}{}", std::env::consts::EXE_SUFFIX));
            println!(
                r#"{{"command":["{}"],"bundle":{{"name":"{}","version":"{}"}},"exported":{{"CUBE_MOCK_BUNDLE":"{}"}}}}"#,
                json_escape(&exe_path.to_string_lossy()),
                json_escape(owner),
                json_escape(&ver),
                json_escape(owner),
            );
            return;
        }
        // Fallback for isolated single-bundle probe (`CUBE_BUNDLE_PATH=<reg>/<name>/<version>`)
        if reg.join("bin").is_dir()
            && let Some(ver) = reg.file_name().and_then(|s| s.to_str())
            && let Some(name) = reg.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str())
            && name == owner
        {
            let exe_name = if cmd == "programmer" { "STM32_Programmer_CLI" } else { cmd };
            let exe_path = reg.join("bin").join(format!("{exe_name}{}", std::env::consts::EXE_SUFFIX));
            println!(
                r#"{{"command":["{}"],"bundle":{{"name":"{}","version":"{}"}},"exported":{{"CUBE_MOCK_BUNDLE":"{}"}}}}"#,
                json_escape(&exe_path.to_string_lossy()),
                json_escape(owner),
                json_escape(ver),
                json_escape(owner),
            );
            return;
        }
        eprintln!("command {cmd} not resolved");
        std::process::exit(1);
    }

    let json_flag = args.iter().any(|a| a == "--json");
    let non_flags: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|s| *s != "--json")
        .collect();

    if non_flags.first().copied() == Some("bundle") {
        match non_flags.get(1).copied() {
            Some("list") if json_flag => {
                let mut arr = Vec::new();
                if let Some(ref reg) = registry {
                    for (n, v, p) in scan_bundles(reg) {
                        arr.push(format!(
                            r#"{{"path":"{}","details":{{"name":"{}","version":"{}","platform":"{}"}}}}"#,
                            json_escape(&p.to_string_lossy()),
                            json_escape(&n),
                            json_escape(&v),
                            host_platform()
                        ));
                    }
                }
                println!("[{}]", arr.join(","));
                return;
            }
            Some("list-online") => {
                println!(
                    r#"[{{"packed_size":1024,"details":{{"name":"cmake","version":"3.29.0","platform":"{p}"}}}},{{"packed_size":1024,"details":{{"name":"ninja","version":"1.12.1","platform":"{p}"}}}}]"#,
                    p = host_platform()
                );
                return;
            }
            Some("install") => {
                let Some(ref reg) = registry else { std::process::exit(2); };
                let broken = std::env::var("MOCK_BROKEN_BUNDLE").ok().as_deref() == Some("1");
                for spec in non_flags.iter().skip(2).filter(|s| !s.starts_with('-')) {
                    let (name, ver) = spec.split_once('@').unwrap_or((spec, "1.0.0"));
                    let vdir = reg.join(name).join(ver);
                    create_tool_dir(&vdir, name, broken);
                }
                return;
            }
            Some("remove") => {
                let Some(ref reg) = registry else { std::process::exit(2); };
                for spec in non_flags.iter().skip(2).filter(|s| !s.starts_with('-')) {
                    if let Some((name, ver)) = spec.split_once('@') {
                        let _ = fs::remove_dir_all(reg.join(name).join(ver));
                    }
                }
                return;
            }
            _ => {}
        }
    }

    if non_flags.first().copied() == Some("cmake") {
        if args.iter().any(|a| a == "--list-presets=configure") {
            println!("Available configure presets:\n\n  \"Debug\" - Debug\n  \"Release\" - Release");
            return;
        }
        if let Some(pos) = args.iter().position(|a| a == "--build") {
            let build_dir = PathBuf::from(&args[pos + 1]);
            let target = args
                .array_windows::<2>()
                .find(|[flag, _]| flag == "--target")
                .map_or_else(|| "app".into(), |[_, val]| val.clone());
            fs::write(build_dir.join(format!("{target}.elf")), minimal_arm_elf()).unwrap();
            return;
        }
        if let Some(pos) = args.iter().position(|a| a == "-B") {
            let build_dir = PathBuf::from(&args[pos + 1]);
            fs::create_dir_all(&build_dir).unwrap();
            write_file_api(&build_dir, "app", registry.as_deref());
            return;
        }
        return;
    }

    if non_flags.first().copied() == Some("programmer") {
        if let Ok(ms_str) = std::env::var("MOCK_PROGRAMMER_SLEEP_MS")
            && let Ok(ms) = ms_str.parse::<u64>()
        {
            eprintln!("partial stderr before stall");
            let _ = std::io::stderr().flush();
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        if args.iter().any(|a| a == "-ob") {
            println!("Device ID   : 0x413\nDevice name : STM32F407\nDevice type : MCU\nFlash size  : 1 MBytes\nOption Bytes Bank 0:\nRDP : 0xAA (Level 0, no protection)\nUSER : 0xFF\nIWDG_SW : 0x1");
            return;
        }
        if let Some(u_pos) = args.iter().position(|a| a == "--upload") {
            let out_path = PathBuf::from(&args[u_pos + 3]);
            if std::env::var("MOCK_TRUNCATED_DUMP").ok().as_deref() == Some("1") {
                fs::write(out_path, b"short").unwrap();
            } else {
                fs::write(out_path, vec![0xA5u8; 1024 * 1024]).unwrap();
            }
            return;
        }
        if args.iter().any(|a| a == "--write" || a == "-w" || a == "--download" || a == "-d") {
            println!("File download complete\nDownload verified successfully\n100%");
            return;
        }
        if args.iter().any(|a| a == "-hardRst" || a == "-rst") {
            println!("Hard reset is performed\nSoftware reset is performed");
            return;
        }
        if args.iter().any(|a| a == "--erase" || a == "-e") {
            println!("Mass erase successfully achieved");
            return;
        }
        println!("ST-LINK SN  : 001122334455\nDevice ID   : 0x413\nDevice name : STM32F407\nDevice type : MCU\nFlash size  : 1 MBytes\nRevision ID : Rev Z\nBoard Name  : NUCLEO");
    }
}
"##;

pub fn mock_cube_executable() -> PathBuf {
    MOCK_CUBE_EXE
        .get_or_init(|| {
            let dir = std::env::temp_dir().join("ochetos-core-mock-cube-v5");
            let _ = std::fs::create_dir_all(&dir);
            let src = dir.join("mock_cube.rs");
            let exe = dir.join(format!("mock-cube{}", std::env::consts::EXE_SUFFIX));
            std::fs::write(&src, MOCK_CUBE_SOURCE).expect("write mock_cube.rs");
            let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
            let status = Command::new(rustc)
                .arg("--edition=2024")
                .arg(&src)
                .arg("-O")
                .arg("-o")
                .arg(&exe)
                .status()
                .expect("invoke rustc for mock_cube");
            assert!(status.success(), "rustc failed compiling mock_cube");
            exe
        })
        .clone()
}

pub fn create_bundle_in_registry(registry: &Path, name: &str, version: &str) -> PathBuf {
    let exe = mock_cube_executable();
    let vdir = registry.join(name).join(version);
    let bin = vdir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let suffix = std::env::consts::EXE_SUFFIX;
    let tools: &[&str] = match name {
        "cmake" => &["cmake"],
        "ninja" => &["ninja"],
        "gnu-tools-for-stm32" => &[
            "arm-none-eabi-gcc",
            "arm-none-eabi-g++",
            "arm-none-eabi-size",
        ],
        "programmer" => &["STM32_Programmer_CLI"],
        _ => &[],
    };
    for t in tools {
        let dst = bin.join(format!("{t}{suffix}"));
        std::fs::copy(&exe, &dst).unwrap();
    }
    vdir
}

pub fn mock_cube_cli(cube_home: &Path, extra_env: HashMap<String, String>) -> CubeCLI {
    CubeCLI::with_env(
        mock_cube_executable(),
        Some(cube_home.to_path_buf()),
        extra_env,
        CommandRunner::new(),
    )
}
