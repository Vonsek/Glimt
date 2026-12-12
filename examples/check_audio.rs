use glimt::audio::check_device;
fn main() {
    for (name, mic) in [("Datorljud", false), ("Mikrofon", true)] {
        match check_device(mic) {
            Ok(()) => println!("{name} OK"),
            Err(e) => {
                eprintln!("{name} {e}");
                std::process::exit(1)
            }
        }
    }
}
