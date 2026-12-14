use glimt::{
    media::{command, encoder, export, probe, run, Preset},
    plan::LIMIT,
};
use std::{fs, path::Path, time::Instant};

#[test]
fn export_real_media() {
    let dir = Path::new("target").join(format!("Glimt export å {}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let large = dir.join("stor.mp4");
    let small = dir.join("kort.mp4");
    run(encoder()
        .unwrap()
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=1280x720:r=30:d=12",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=12",
            "-c:a",
            "aac",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            "8",
        ])
        .arg(&large))
    .unwrap();
    let before = fs::metadata(&large).unwrap().len();
    assert!(before > LIMIT);
    let timer = Instant::now();
    let out = export(&large, Preset::Share).unwrap();
    let after = fs::metadata(&out).unwrap().len();
    println!("{before} -> {after} bytes in {:?}", timer.elapsed());
    assert!(after <= LIMIT && after > 100_000);
    let info = probe(&out).unwrap();
    assert_eq!(info.fps, 30.);
    assert!(info.sound && (info.duration - 12.).abs() < 0.1);
    assert_eq!(fs::metadata(&large).unwrap().len(), before);
    let larger = glimt::plan::SizeLimit::Mb50;
    assert_eq!(
        glimt::media::export_with_limit(&large, Preset::Share, larger, &[glimt::encode::SOFTWARE])
            .unwrap(),
        large
    );
    run(encoder()
        .unwrap()
        .arg("-i")
        .arg(&large)
        .args(["-an", "-t", "1", "-c:v", "copy"])
        .arg(&small))
    .unwrap();
    assert_eq!(export(&small, Preset::Share).unwrap(), small);
    let gif = export(&small, Preset::Gif).unwrap();
    let frames = run(command("ffprobe.exe")
        .unwrap()
        .args([
            "-count_frames",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "csv=p=0",
        ])
        .arg(&gif))
    .unwrap();
    assert_eq!(frames, "15");
    assert!(!probe(&gif).unwrap().sound);
    fs::remove_dir_all(dir).unwrap();
}
