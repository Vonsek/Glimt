use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Store a small BGRA icon with a crop frame and a recording dot.
    let mut icon = vec![0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 32, 0];
    for n in [4264_u32, 22, 40, 32, 64, 0x00200001, 0, 4096, 0, 0, 0, 0] {
        icon.extend(n.to_le_bytes());
    }
    for y in 0..32_i32 {
        for x in 0..32_i32 {
            let dx = x.min(31 - x);
            let dy = y.min(31 - y);
            let color = if (7 - dx).max(0).pow(2) + (7 - dy).max(0).pow(2) > 54 {
                [0, 0, 0, 0]
            } else if (2 * x - 31).pow(2) + (2 * y - 31).pow(2) <= 65 {
                [121, 119, 255, 255]
            } else if (5..=11).contains(&dx) && (5..=11).contains(&dy) && (dx <= 7 || dy <= 7) {
                [193, 237, 105, 255]
            } else {
                [39, 30, 23, 255]
            };
            icon.extend(color);
        }
    }
    icon.extend([0; 128]);
    fs::write(out.join("glimt.ico"), icon).unwrap();
    fs::write(out.join("glimt.rc"), "101 ICON \"glimt.ico\"\n").unwrap();
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
        .join(r"Windows Kits\10\bin");
    let rc = fs::read_dir(kits)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|dir| dir.path().join(r"x64\rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(rc)
        .current_dir(&out)
        .args(["/nologo", "glimt.rc"])
        .status()
        .expect("Windows SDK rc.exe required");
    assert!(status.success());
    println!(
        "cargo:rustc-link-arg-bin=glimt={}",
        out.join("glimt.res").display()
    );
}
