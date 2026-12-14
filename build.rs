use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=assets/glimt.svg");
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(
        include_bytes!("assets/glimt.svg"),
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .unwrap();
    let sizes = [
        16u32, 20, 24, 28, 32, 35, 40, 42, 48, 49, 56, 60, 63, 64, 70, 77, 80, 84, 96, 112, 128,
        256,
    ];
    let mut icon = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut images = Vec::new();
    for size in sizes {
        let mut pixels = tiny_skia::Pixmap::new(size, size).unwrap();
        let k = size as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(k, k),
            &mut pixels.as_mut(),
        );
        let png = pixels.encode_png().unwrap();
        icon.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        icon.extend((png.len() as u32).to_le_bytes());
        icon.extend(((6 + 16 * sizes.len() + images.len()) as u32).to_le_bytes());
        images.extend(png);
    }
    icon.extend(images);
    fs::write(out.join("glimt.ico"), icon).unwrap();
    println!("cargo:rerun-if-changed=assets/glimt.manifest");
    fs::copy("assets/glimt.manifest", out.join("glimt.manifest")).unwrap();
    fs::write(
        out.join("glimt.rc"),
        "101 ICON \"glimt.ico\"\n1 24 \"glimt.manifest\"\n",
    )
    .unwrap();
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !msvc {
        // MinGW: compile the same resource script with windres into a linkable object.
        let windres = env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
        let status = Command::new(windres)
            .current_dir(&out)
            .args(["glimt.rc", "-O", "coff", "-o", "glimt.res.o"])
            .status()
            .expect("windres required for the GNU target");
        assert!(status.success());
        println!(
            "cargo:rustc-link-arg-bin=glimt={}",
            out.join("glimt.res.o").display()
        );
        return;
    }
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
